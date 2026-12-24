//! Small windows over the game (pacer display, overlay) and their global shortcuts. They live while other pages are
//! open, and they never enter the game: only ordinary transparent windows on top.
use dh_core::theme::P;
use eframe::egui::{self, Rect, Sense, Shape, Stroke, Ui, Vec2, ViewportBuilder, ViewportCommand, ViewportId, pos2};
use eframe::{egui_glow, glow};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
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

/// Keeps a window over everything while `open`. Call once. `paint` draws it and asks for its own next repaint.
pub fn window(ctx: &egui::Context, name: &'static str, open: Arc<AtomicBool>, through: Arc<AtomicBool>, paint: impl Fn(&mut Ui) + Send + Sync + 'static) {
    let paint = Arc::new(paint);
    ctx.on_end_pass(name, Arc::new(move |ui| {
        let c = ui.ctx();
        if c.viewport_id() != ViewportId::ROOT || !open.load(Relaxed) {
            return; // not shown in a pass of the main window: egui closes it
        }
        let b = ViewportBuilder::default().with_title(name).with_decorations(false).with_transparent(true).with_always_on_top().with_taskbar(false).with_active(false).with_resizable(false).with_mouse_passthrough(through.load(Relaxed));
        let (paint, open) = (paint.clone(), open.clone());
        c.show_viewport_deferred(id(name), b, move |ui, _| {
            clear(ui);
            if open.load(Relaxed) {
                paint(ui);
            }
        });
    }));
}
pub fn id(name: &str) -> ViewportId {
    ViewportId::from_hash_of(name)
}
/// Opens or closes: the main window has to run once, also when it is hidden in the tray.
pub fn wake(ctx: &egui::Context, name: &str) {
    ctx.request_repaint_of(ViewportId::ROOT);
    ctx.request_repaint_of(id(name));
}
/// The app clears every window with one colour; this one has to start fully transparent.
fn clear(ui: &Ui) {
    let cb = egui_glow::CallbackFn::new(|_, p| unsafe {
        use glow::HasContext;
        p.gl().clear_color(0.0, 0.0, 0.0, 0.0);
        p.gl().clear(glow::COLOR_BUFFER_BIT);
    });
    ui.painter().add(Shape::Callback(egui::PaintCallback { rect: ui.ctx().content_rect(), callback: Arc::new(cb) }));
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
/// Moves and resizes the window being drawn, only when needed.
pub fn settle(ui: &Ui, pos: egui::Pos2, size: Vec2) {
    let c = ui.ctx();
    let (at, now) = c.input(|i| (i.viewport().outer_rect, i.viewport().inner_rect));
    if now.is_none_or(|r| (r.size() - size).abs().max_elem() > 1.0) {
        c.send_viewport_cmd(ViewportCommand::InnerSize(size));
    }
    if at.is_none_or(|r| (r.min - pos).abs().max_elem() > 1.0) {
        c.send_viewport_cmd(ViewportCommand::OuterPosition(pos));
    }
}

/// Frame times: a flat line is even pacing. The dashed line is the target.
pub fn scope(ui: &mut Ui, size: Vec2, v: &[f32], target: Option<f32>, label: &str) {
    let (r, resp) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter().with_clip_rect(r);
    let t = target.unwrap_or(16.66);
    let max = (t * 2.2).max(25.0);
    let y = |ms: f32| (r.bottom() - ms / max * r.height()).clamp(r.top() + 2.0, r.bottom() - 2.0);
    if let Some(t) = target {
        p.extend(Shape::dashed_line(&[pos2(r.left(), y(t)), pos2(r.right(), y(t))], Stroke::new(1.0, P.corona.gamma_multiply(0.4)), 4.0, 4.0));
    }
    if v.len() < 2 {
        p.hline(r.x_range(), r.center().y, Stroke::new(1.0, P.line_strong));
    } else {
        let step = r.width() / (v.len() - 1) as f32;
        for (i, w) in v.windows(2).enumerate() {
            let x = r.left() + i as f32 * step;
            // well over the target: the frame the player feels
            let c = if target.is_some_and(|t| w[1] > t * 1.35) { P.bad } else { P.corona };
            p.line_segment([pos2(x, y(w[0])), pos2(x + step, y(w[1]))], Stroke::new(1.6, c));
        }
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, label));
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::vec2;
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
