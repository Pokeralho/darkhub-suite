//! What the windows over a game have in common: global shortcuts, the place in a corner, something to see them over.
use dh_core::theme::P;
use eframe::egui::{self, Color32, Mesh, Rect, Shape, Stroke, Vec2, pos2, vec2};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// "Ctrl+Shift+F9" as modifiers and key code. Only F1 to F24 may stand alone.
pub fn parse_hotkey(s: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let mut m = HOT_KEY_MODIFIERS(0);
    let mut key = None;
    for p in s.split('+').map(|p| p.trim().to_uppercase()) {
        match p.as_str() {
            "CTRL" | "CONTROL" => m |= MOD_CONTROL,
            "SHIFT" => m |= MOD_SHIFT,
            "ALT" => m |= MOD_ALT,
            _ if key.is_some() => return None,
            p => {
                let f = p.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n));
                let c = p.as_bytes();
                key = Some(match f {
                    Some(n) => 0x6F + n,
                    None if c.len() == 1 && c[0].is_ascii_alphanumeric() => c[0] as u32,
                    None => return None,
                });
            }
        }
    }
    let k = key?;
    ((0x70..=0x87).contains(&k) || m.0 & (MOD_CONTROL.0 | MOD_ALT.0) != 0).then_some((m, k))
}

/// A global shortcut, released when dropped.
pub struct Hotkey {
    thread: u32,
    join: Option<std::thread::JoinHandle<()>>,
}
impl Hotkey {
    /// The error is a text key.
    pub fn new(keys: &str, mut pressed: impl FnMut() + Send + 'static) -> Result<Self, &'static str> {
        let (m, k) = parse_hotkey(keys).ok_or("ovl.hotkeyInvalid")?;
        let (tx, rx) = std::sync::mpsc::channel();
        let join = std::thread::spawn(move || unsafe {
            let mut msg = MSG::default();
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE); // creates the queue, so the end message is never lost
            let ok = RegisterHotKey(None, 1, m | MOD_NOREPEAT, k).is_ok();
            let _ = tx.send(ok.then(|| GetCurrentThreadId()));
            if !ok {
                return;
            }
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                if msg.message == WM_HOTKEY {
                    pressed();
                }
            }
            let _ = UnregisterHotKey(None, 1);
        });
        match rx.recv().ok().flatten() {
            Some(thread) => Ok(Self { thread, join: Some(join) }),
            None => Err("ovl.hotkeyInUse"),
        }
    }
}
impl Drop for Hotkey {
    fn drop(&mut self) {
        let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// Where a box of `size` goes in the area, by corner: t/m/b and l/c/r.
pub fn place(area: Rect, size: Vec2, corner: &str, offset: Vec2) -> egui::Pos2 {
    let (v, h) = corner.split_at_checked(1).unwrap_or(("t", "l"));
    let x = match h {
        "c" => area.center().x - size.x / 2.0,
        "r" => area.right() - size.x,
        _ => area.left(),
    };
    let y = match v {
        "m" => area.center().y - size.y / 2.0,
        "b" => area.bottom() - size.y,
        _ => area.top(),
    };
    pos2(x, y) + offset
}

/// What the overlay may have behind it: a dusk, a bright day, a night.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum Sky {
    #[default]
    Dusk,
    Day,
    Night,
}
/// A city that belongs to no game, to see an overlay over something. The same one every time.
pub fn scene(p: &egui::Painter, r: Rect, sky: Sky) {
    let c = Color32::from_rgb;
    let (skies, city, lit) = match sky {
        Sky::Dusk => ([c(23, 25, 40), c(78, 58, 78), c(196, 122, 96)], [c(96, 68, 82), c(52, 43, 58), c(17, 16, 22)], c(247, 204, 140)),
        Sky::Day => ([c(116, 164, 212), c(176, 206, 230), c(240, 240, 232)], [c(186, 202, 214), c(146, 166, 184), c(86, 104, 124)], c(226, 238, 246)),
        Sky::Night => ([c(5, 6, 10), c(11, 12, 20), c(24, 23, 36)], [c(21, 21, 33), c(14, 14, 23), c(7, 7, 11)], c(214, 178, 122)),
    };
    let p = p.with_clip_rect(r.intersect(p.clip_rect()));
    let (w, h) = (r.width(), r.height());
    let at = |x: f32, y: f32| pos2(r.left() + w * x, r.top() + h * y);
    // the same number for the same place, from 0 to 1
    let luck = |n: u32| {
        let x = (n as f32 * 12.9898).sin() * 43758.547;
        x - x.floor()
    };
    let mut m = Mesh::default();
    for (i, (y, c)) in [0.0, 0.5, 0.86].into_iter().zip(skies).enumerate() {
        m.colored_vertex(at(0.0, y), c);
        m.colored_vertex(at(1.0, y), c);
        if i > 0 {
            let b = i as u32 * 2;
            m.add_triangle(b - 2, b - 1, b);
            m.add_triangle(b - 1, b, b + 1);
        }
    }
    p.add(Shape::mesh(m));
    let glow = |c: egui::Pos2, reach: f32, tint: Color32| {
        let mut m = Mesh::default();
        for i in 0..=48u32 {
            let u = Vec2::angled(i as f32 * std::f32::consts::TAU / 48.0);
            for (far, much) in [(0.0, 1.0), (0.3, 0.55), (0.62, 0.18), (1.0, 0.0)] {
                m.colored_vertex(c + reach * far * u, tint.gamma_multiply(much));
            }
            if i > 0 {
                for b in i * 4..i * 4 + 3 {
                    m.add_triangle(b - 4, b - 3, b);
                    m.add_triangle(b - 3, b, b + 1);
                }
            }
        }
        p.add(Shape::mesh(m));
    };
    let (sun, size) = (at(0.665, 0.34), h * 0.15);
    match sky {
        Sky::Dusk => {
            glow(sun, size * 4.4, P.corona.gamma_multiply(0.75));
            p.circle_filled(sun, size, c(20, 18, 26));
            dh_core::ui::crescent(&p, sun, size + 1.0, (size * 0.1).max(1.5), -2.3, P.corona);
        }
        Sky::Day => {
            glow(sun, size * 5.0, Color32::from_white_alpha(190));
            p.circle_filled(sun, size * 0.7, Color32::WHITE);
        }
        Sky::Night => {
            for i in 0..46 {
                p.circle_filled(at(luck(i), luck(i + 100) * 0.55), 0.5 + luck(i + 200) * 0.6, Color32::from_white_alpha((40.0 + luck(i + 300) * 120.0) as u8));
            }
            glow(sun, size * 3.0, Color32::from_white_alpha(30));
            dh_core::ui::crescent(&p, sun, size * 0.8, size * 0.42, 0.7, c(220, 216, 204));
        }
    }
    // three rows of buildings, each nearer and darker
    for (row, (color, (low, high))) in city.into_iter().zip([(0.16, 0.34), (0.1, 0.4), (0.03, 0.27)]).enumerate() {
        let row = row as u32;
        let (mut x, mut n) = (r.left() - h * 0.04 * row as f32, row * 1000 + 7);
        if row == 1 {
            tower(&p, at(0.86, 1.0), h * 0.66, city[1]);
        }
        while x < r.right() {
            let wide = h * (0.055 + 0.085 * luck(n)) * (0.8 + 0.35 * row as f32);
            // one or two stand out, as in any city
            let tall = h * (low + (high - low) * luck(n + 57).powf(1.6));
            let b = Rect::from_min_max(pos2(x, r.bottom() - tall), pos2(x + wide, r.bottom()));
            p.rect_filled(b, 0, color);
            match n % 5 {
                0 => {
                    p.vline(b.center().x, b.top() - h * 0.055..=b.top(), Stroke::new((h * 0.005).max(1.0), color));
                }
                1 => {
                    p.rect_filled(Rect::from_min_size(b.left_top() + vec2(wide * 0.2, -h * 0.02), vec2(wide * 0.45, h * 0.03)), 0, color);
                }
                2 => {
                    p.rect_filled(Rect::from_min_size(b.left_top() + vec2(wide * 0.55, -h * 0.035), vec2(wide * 0.3, h * 0.04)), 0, color);
                }
                _ => {}
            }
            // a few people are at home
            let cell = h * 0.017;
            if row > 0 {
                for i in 0..((tall / cell / 2.2) as u32 * (wide / cell / 2.2) as u32).min(60) {
                    if luck(n * 31 + i) > if sky == Sky::Day { 0.45 } else { 0.8 } {
                        let cols = ((wide / cell / 2.2) as u32).max(1);
                        let q = b.left_top() + vec2(cell * (0.9 + (i % cols) as f32 * 2.1), cell * (1.2 + (i / cols) as f32 * 2.2));
                        p.rect_filled(Rect::from_min_size(q, vec2(cell, cell * 0.8)), 0, lit.gamma_multiply(if sky == Sky::Day { 0.3 } else { 0.35 + 0.5 * luck(n + i) }));
                    }
                }
            }
            x += wide - 0.5;
            n += 1;
        }
    }
}
/// The one everybody knows from Tokyo, `tall` over the ground at `foot`.
fn tower(p: &egui::Painter, foot: egui::Pos2, tall: f32, color: Color32) {
    // half of its width at each height
    let half = |y: f32| tall * (0.145 * (1.0 - y).powf(2.4) + 0.012);
    let at = |side: f32, y: f32| foot + vec2(side * half(y), -tall * y);
    let line = Stroke::new((tall * 0.013).max(1.0), color);
    for side in [-1.0, 1.0] {
        p.add(Shape::line((0..=16).map(|i| at(side, i as f32 / 16.0 * 0.84)).collect(), line));
    }
    let steps: Vec<f32> = (0..=11).map(|i| 0.84 * (1.0 - (1.0 - i as f32 / 11.0).powf(1.35))).collect();
    for (i, y) in steps.windows(2).enumerate() {
        let side = if i % 2 == 0 { 1.0 } else { -1.0 };
        p.line_segment([at(-side, y[0]), at(side, y[1])], Stroke::new(line.width * 0.6, color));
        p.line_segment([at(-1.0, y[0]), at(1.0, y[0])], Stroke::new(line.width * 0.6, color));
    }
    for (y, wide) in [(0.45, 1.7), (0.74, 2.2)] {
        let w = half(y) * wide;
        p.rect_filled(Rect::from_center_size(foot - vec2(0.0, tall * y), vec2(w * 2.0, tall * 0.035)), 0, color);
    }
    p.line_segment([foot - vec2(0.0, tall * 0.84), foot - vec2(0.0, tall)], line);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcuts() {
        assert_eq!(parse_hotkey("Ctrl+Shift+F9"), Some((MOD_CONTROL | MOD_SHIFT, 0x78)));
        assert_eq!(parse_hotkey("alt + k"), Some((MOD_ALT, b'K' as u32)));
        assert_eq!(parse_hotkey("F24").map(|x| x.1), Some(0x87));
        for bad in ["", "K", "Shift+K", "Ctrl", "Ctrl+A+B", "Ctrl+F25", "Ctrl+é"] {
            assert_eq!(parse_hotkey(bad), None, "{bad}");
        }
    }
    #[test]
    fn corners() {
        let a = Rect::from_min_size(pos2(100.0, 0.0), vec2(1000.0, 500.0));
        assert_eq!(place(a, vec2(200.0, 100.0), "tl", Vec2::ZERO), pos2(100.0, 0.0));
        assert_eq!(place(a, vec2(200.0, 100.0), "br", vec2(-8.0, -8.0)), pos2(892.0, 392.0));
        assert_eq!(place(a, vec2(200.0, 100.0), "mc", Vec2::ZERO), pos2(500.0, 200.0));
        assert_eq!(place(a, vec2(200.0, 100.0), "", Vec2::ZERO), pos2(100.0, 0.0));
    }
}
