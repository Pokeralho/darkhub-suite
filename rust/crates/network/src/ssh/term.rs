//! The terminal drawn in egui: screen, selection, search, keyboard and mouse.
use super::conn::{Session, Status};
use super::vault::TermSettings;
use crate::lock;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use eframe::egui::{self, Color32, CursorIcon, Event, EventFilter, FontId, Key, Modifiers, PointerButton, Rect, Response, Sense, Ui, pos2, text::LayoutJob, vec2};
use vt100::{Color, MouseProtocolEncoding as Enc, MouseProtocolMode as Mouse, Screen};

/// What the server asks the terminal and the answers.
#[derive(Default)]
pub struct Events {
    pub reply: Vec<u8>,
    pub title: String,
    pub bell: bool,
}
impl vt100::Callbacks for Events {
    fn audible_bell(&mut self, _: &mut Screen) {
        self.bell = true;
    }
    fn set_window_title(&mut self, _: &mut Screen, t: &[u8]) {
        self.title = String::from_utf8_lossy(t).chars().filter(|c| !c.is_control()).take(80).collect();
    }
    fn unhandled_csi(&mut self, s: &mut Screen, i1: Option<u8>, _: Option<u8>, p: &[&[u16]], c: char) {
        let n = p.first().and_then(|p| p.first()).copied().unwrap_or(0);
        match (i1, c, n) {
            (None, 'n', 5) => self.reply.extend(b"\x1b[0n"),
            (None, 'n', 6) => {
                let (r, c) = s.cursor_position();
                self.reply.extend(format!("\x1b[{};{}R", r + 1, c + 1).bytes());
            }
            (None, 'c', _) => self.reply.extend(b"\x1b[?1;2c"),
            (Some(b'>'), 'c', _) => self.reply.extend(b"\x1b[>0;276;0c"),
            _ => {}
        }
    }
}

/// Removes colours and cursor movement for the log file, across pieces of output.
#[derive(Default)]
pub struct Strip(u8);
impl Strip {
    pub fn run(&mut self, t: &str) -> String {
        let mut o = String::with_capacity(t.len());
        for c in t.chars() {
            self.0 = match (self.0, c) {
                (0, '\x1b') => 1,
                (0, _) => {
                    if c == '\n' || c == '\t' || !c.is_control() {
                        o.push(c);
                    }
                    0
                }
                (1, '[') => 2,
                (1, ']' | 'P' | '_' | '^' | 'X') => 3,
                (1, '(' | ')' | '*' | '+' | '#' | ' ') => 4,
                (2, '\x40'..='\x7e') | (3, '\x07') | (4 | 1, _) => 0,
                (3, '\x1b') => 4, // the end of a title is ESC and a backslash
                (s, _) => s,
            };
        }
        o
    }
}

pub struct Theme {
    pub id: &'static str,
    pub name: &'static str,
    pub bg: u32,
    pub fg: u32,
    pub cursor: u32,
    pub ansi: [u32; 16],
}
pub const THEMES: [Theme; 4] = [
    Theme { id: "darkhub-midnight", name: "DarkHub Midnight", bg: 0x0b0a09, fg: 0xdad6cf, cursor: 0xefe5d0, ansi: [0x1b1e23, 0xf47174, 0x7fd6a4, 0xe8c872, 0x7aa7ff, 0xc49cff, 0x78d3e6, 0xd4d8de, 0x5b616b, 0xff8e90, 0x9ae6bc, 0xf4d98d, 0x9cc4ff, 0xd7b8ff, 0x9be4f2, 0xf4f6f8] },
    Theme { id: "frost-light", name: "DarkHub Light", bg: 0xf5f7fa, fg: 0x1f2933, cursor: 0x2563eb, ansi: [0x1f2933, 0xc2302c, 0x22863a, 0xa46a00, 0x2563eb, 0x8250df, 0x0b7f8c, 0xd0d7de, 0x57606a, 0xe5534b, 0x2da44e, 0xbf8700, 0x3b82f6, 0xa371f7, 0x1b9aaa, 0xffffff] },
    Theme { id: "solarized-dark", name: "Solarized Dark", bg: 0x002b36, fg: 0x93a1a1, cursor: 0x93a1a1, ansi: [0x073642, 0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198, 0xeee8d5, 0x586e75, 0xcb4b16, 0x93a1a1, 0x839496, 0x657b83, 0x6c71c4, 0x93a1a1, 0xfdf6e3] },
    Theme { id: "matrix", name: "Phosphor", bg: 0x050805, fg: 0x7ee787, cursor: 0x7ee787, ansi: [0x0d140d, 0xff7b72, 0x7ee787, 0xd2a8ff, 0x79c0ff, 0xd2a8ff, 0xa5d6ff, 0xc9d1d9, 0x3c5a3c, 0xffa198, 0xaff5b4, 0xe2c5ff, 0xa5d6ff, 0xe2c5ff, 0xc6e6ff, 0xf0f6fc] },
];
pub fn theme(id: &str) -> &'static Theme {
    THEMES.iter().find(|t| t.id == id).unwrap_or(&THEMES[0])
}
fn rgb(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}
impl Theme {
    fn color(&self, c: Color, default: u32, bold: bool) -> Color32 {
        match c {
            Color::Default => rgb(default),
            Color::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
            Color::Idx(i @ 0..8) if bold => rgb(self.ansi[i as usize + 8]),
            Color::Idx(i @ 0..16) => rgb(self.ansi[i as usize]),
            Color::Idx(i @ 16..232) => {
                let v = |n: u8| if n == 0 { 0 } else { 55 + n * 40 };
                let i = i - 16;
                Color32::from_rgb(v(i / 36), v(i / 6 % 6), v(i % 6))
            }
            Color::Idx(i) => Color32::from_gray(8 + (i - 232) * 10),
        }
    }
}

/// A place in the whole history: line counted from the oldest one kept, and column.
type At = (usize, u16);

fn font(set: &TermSettings, zoom: f32) -> FontId {
    if set.font.is_empty() { theme::mono(set.font_size + zoom) } else { FontId::new(set.font_size + zoom, egui::FontFamily::Name(set.font.as_str().into())) }
}

/// A few made-up lines, to see font, theme and cursor before using them.
pub fn sample(ui: &mut Ui, set: &TermSettings, size: egui::Vec2) {
    let (th, font) = (theme(&set.default_theme_id), font(set, 0.0));
    let (r, resp) = ui.allocate_exact_size(size, Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Terminal"));
    let p = ui.painter_at(r);
    p.rect(r, 10.0, rgb(th.bg), egui::Stroke::new(1.0, P.line), egui::StrokeKind::Inside);
    let (cw, ch) = ui.ctx().fonts_mut(|f| (f.glyph_width(&font, 'M'), (f.row_height(&font) * set.line_height).round()));
    let c = |i: usize| rgb(th.ansi[i]);
    let (you, at, fg) = (("eu@servidor", c(10)), ("~", c(12)), rgb(th.fg));
    let lines: [Vec<(&str, Color32)>; 5] = [
        vec![you, (":", fg), at, ("$ ls -l", fg)],
        vec![("drwxr-xr-x  2 eu  4096  ", c(8)), ("fotos", c(12))],
        vec![("-rwxr-xr-x  1 eu   812  ", c(8)), ("backup.sh", c(10))],
        vec![("-rw-r--r--  1 eu  1024  ", c(8)), ("notas.txt", fg)],
        vec![you, (":", fg), at, ("$ ", fg)],
    ];
    let mut y = r.top() + 12.0;
    let last = (((r.height() - 24.0) / ch) as usize).clamp(1, lines.len());
    let skip = lines.len() - last; // the line with the cursor is always there
    for l in &lines[skip..] {
        let mut x = r.left() + 14.0;
        for (text, color) in l {
            let g = p.layout_no_wrap((*text).into(), font.clone(), *color);
            p.galley(pos2(x, y + (ch - g.size().y) / 2.0), g, *color);
            x += cw * text.chars().count() as f32;
        }
        if std::ptr::eq(l, &lines[lines.len() - 1]) {
            let phase = ui.input(|i| i.time) % 1.2;
            if set.cursor_blink {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(if phase < 0.6 { 0.6 - phase } else { 1.2 - phase }));
            }
            if !set.cursor_blink || phase < 0.6 {
                cursor(&p, Rect::from_min_size(pos2(x, y), vec2(cw, ch)), &set.cursor_style, rgb(th.cursor));
            }
        }
        y += ch;
    }
}
fn cursor(p: &egui::Painter, c: Rect, style: &str, color: Color32) {
    let r = match style {
        "bar" => Rect::from_min_size(c.min, vec2(2.0, c.height())),
        "underline" => Rect::from_min_max(pos2(c.left(), c.bottom() - 2.0), c.max),
        _ => c,
    };
    p.rect_filled(r, 0.0, color);
}
/// A theme to choose, painted with its own colours.
pub fn theme_tile(ui: &mut Ui, th: &Theme, on: bool) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 62.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, th.name));
    let hot = dh_core::motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), dh_core::motion::FAST);
    let edge = if on || resp.has_focus() { P.corona } else { P.line.lerp_to_gamma(P.faint, hot) };
    let p = ui.painter_at(r.expand(1.0));
    p.rect(r, 10.0, rgb(th.bg), egui::Stroke::new(if on { 1.5 } else { 1.0 }, edge), egui::StrokeKind::Inside);
    let fg = rgb(th.fg);
    let g = dh_core::ui::text_in(ui, th.name, theme::medium(12.5), fg, r.width() - 40.0, 1);
    p.galley(pos2(r.left() + 12.0, r.top() + 11.0), g, fg);
    for (i, c) in [9, 11, 10, 14, 12, 13].into_iter().enumerate() {
        p.circle_filled(pos2(r.left() + 17.0 + i as f32 * 14.0, r.bottom() - 16.0), 4.0 + 0.6 * hot, rgb(th.ansi[c]));
    }
    if on {
        dh_core::ui::icon_at(ui, "CheckCircle", pos2(r.right() - 17.0, r.top() + 18.0), 15.0, fg);
    }
    resp
}

/// How a pane looks at its session.
#[derive(Default)]
pub struct View {
    /// With the lines counted from the oldest one kept.
    sel: Option<(At, At)>,
    /// Lines above the bottom.
    pub back: usize,
    /// `State::scrolled` when it was last drawn.
    seen: usize,
    pub zoom: f32,
    wheel: f32,
    pub find: Option<String>,
    found: Option<At>,
    pressed: Option<u8>,
    cell: (u16, u16),
}

impl View {
    /// Who is reading the history stays on the same lines while output arrives. `len`: lines kept above the screen.
    fn follow(&mut self, scrolled: usize, len: usize) {
        if scrolled < self.seen {
            // connected again: another session, with a history of its own
            *self = Self { zoom: self.zoom, ..Default::default() };
        }
        if self.back > 0 {
            self.back += scrolled - self.seen;
        }
        self.seen = scrolled;
        self.back = self.back.min(len);
    }
}

/// What the page must do after drawing the terminal.
#[derive(Default)]
pub struct Did {
    pub input: Vec<u8>,
    /// Not typed yet: the page asks first when it would run something.
    pub paste: Option<String>,
    pub copy: Option<String>,
    pub bell: bool,
}

/// Runs `f` over the lines `from..=to` of the history. The view goes back to where it was.
fn lines(s: &mut Screen, from: usize, to: usize, mut f: impl FnMut(usize, &Screen, u16)) {
    let (old, rows) = (s.scrollback(), usize::from(s.size().0.get()));
    let len = s.scrollback_len();
    let mut i = from;
    while i <= to && i < len + rows {
        let back = len.saturating_sub(i);
        s.set_scrollback(back);
        let top = len - back;
        while i <= to && i < top + rows {
            f(i, s, (i - top) as u16);
            i += 1;
        }
    }
    s.set_scrollback(old);
}

fn row_text(s: &Screen, row: u16, a: u16, b: u16) -> String {
    let mut o = String::new();
    for c in a..b {
        if let Some(x) = s.cell(row, c).filter(|x| !x.is_wide_continuation()) {
            o += if x.has_contents() { x.contents() } else { " " };
        }
    }
    o
}

pub fn selected(s: &mut Screen, (a, b): (At, At)) -> String {
    let (a, b) = (a.min(b), a.max(b));
    let cols = s.size().1.get();
    let mut o = String::new();
    lines(s, a.0, b.0, |i, s, r| {
        let whole = i < b.0;
        let t = row_text(s, r, if i == a.0 { a.1 } else { 0 }, if whole { cols } else { (b.1 + 1).min(cols) });
        if whole && s.row_wrapped(r) {
            o += &t;
        } else {
            o += t.trim_end();
            if whole {
                o.push('\n');
            }
        }
    });
    o
}

/// Next line, upwards from `before`, with the text. Wraps around once.
fn search(s: &mut Screen, what: &str, before: Option<At>) -> Option<At> {
    let what = what.to_lowercase();
    if what.is_empty() {
        return None;
    }
    let last = s.scrollback_len() + usize::from(s.size().0.get());
    let mut hits: Vec<At> = vec![];
    lines(s, 0, last, |i, s, r| {
        let t = row_text(s, r, 0, s.size().1.get()).to_lowercase();
        hits.extend(t.match_indices(&what).map(|(p, _)| (i, t[..p].chars().count() as u16)));
    });
    hits.iter().rev().find(|h| before.is_none_or(|b| **h < b)).or(hits.last()).copied()
}

/// The bytes of a key that is not plain text. `None`: the key means nothing here.
pub fn key_bytes(k: Key, m: Modifiers, app_cursor: bool) -> Option<Vec<u8>> {
    let n = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.ctrl);
    let csi = |c: char| if n > 1 { format!("\x1b[1;{n}{c}") } else if app_cursor { format!("\x1bO{c}") } else { format!("\x1b[{c}") };
    let tilde = |c: u8| if n > 1 { format!("\x1b[{c};{n}~") } else { format!("\x1b[{c}~") };
    let f14 = |c: char| if n > 1 { format!("\x1b[1;{n}{c}") } else { format!("\x1bO{c}") };
    let s = match k {
        Key::ArrowUp => csi('A'),
        Key::ArrowDown => csi('B'),
        Key::ArrowRight => csi('C'),
        Key::ArrowLeft => csi('D'),
        Key::Home => csi('H'),
        Key::End => csi('F'),
        Key::Insert => tilde(2),
        Key::Delete => tilde(3),
        Key::PageUp => tilde(5),
        Key::PageDown => tilde(6),
        Key::F1 => f14('P'),
        Key::F2 => f14('Q'),
        Key::F3 => f14('R'),
        Key::F4 => f14('S'),
        Key::F5 => tilde(15),
        Key::F6 => tilde(17),
        Key::F7 => tilde(18),
        Key::F8 => tilde(19),
        Key::F9 => tilde(20),
        Key::F10 => tilde(21),
        Key::F11 => tilde(23),
        Key::F12 => tilde(24),
        Key::Enter => if m.alt { "\x1b\r" } else { "\r" }.into(),
        Key::Tab => if m.shift { "\x1b[Z" } else { "\t" }.into(),
        Key::Escape => "\x1b".into(),
        Key::Backspace => match (m.ctrl, m.alt) {
            (true, _) => "\x08",
            (_, true) => "\x1b\x7f",
            _ => "\x7f",
        }
        .into(),
        // Ctrl+Alt is AltGr on many keyboards: there the text event has the character
        _ if m.ctrl && !m.alt => {
            let name = k.symbol_or_name();
            let c = match k {
                Key::Space => 0,
                Key::OpenBracket => 0x1b,
                Key::Backslash => 0x1c,
                Key::CloseBracket => 0x1d,
                Key::Num6 => 0x1e,
                Key::Minus | Key::Slash => 0x1f,
                _ if name.len() == 1 && name.as_bytes()[0].is_ascii_uppercase() => name.as_bytes()[0] & 0x1f,
                _ => return None,
            };
            return Some(vec![c]);
        }
        _ if m.alt && !m.ctrl => {
            let n = k.symbol_or_name();
            if n.len() != 1 {
                return None;
            }
            format!("\x1b{}", if m.shift { n.to_string() } else { n.to_lowercase() })
        }
        _ => return None,
    };
    Some(s.into_bytes())
}

pub fn mouse_bytes(e: Enc, button: u8, col: u16, row: u16, down: bool) -> Vec<u8> {
    match e {
        Enc::Sgr => format!("\x1b[<{button};{};{}{}", col + 1, row + 1, if down { 'M' } else { 'm' }).into_bytes(),
        _ => vec![0x1b, b'[', b'M', 32 + if down { button } else { 3 }, 33 + col.min(222) as u8, 33 + row.min(222) as u8],
    }
}

/// Text ready to be typed: line ends become Enter and, if the program asked, the mark of a paste around it.
/// Other control characters are left out: they are keys (Ctrl+C, Esc), and an end mark would let the text act as typed.
pub fn paste_bytes(t: &str, bracketed: bool) -> Vec<u8> {
    let t: String = t.replace("\r\n", "\r").replace('\n', "\r").chars().filter(|c| !c.is_control() || matches!(c, '\r' | '\t')).collect();
    if bracketed { format!("\x1b[200~{t}\x1b[201~") } else { t }.into_bytes()
}

/// The text would run something without another Enter. In a marked paste, one line only waits at the prompt.
pub fn runs(t: &str, bracketed: bool) -> bool {
    let ends = ['\n', '\r'];
    t.trim_end_matches(ends).contains(ends) || !bracketed && t.ends_with(ends)
}

/// Alt+key comes as a key and again as its text: the second is not typed.
fn twice(e: &Event, alt: &mut bool) -> bool {
    match e {
        Event::Key { key, pressed: true, modifiers: m, .. } => {
            *alt = m.alt && !m.ctrl && key_bytes(*key, *m, false).is_some();
            false
        }
        Event::Text(_) => std::mem::take(alt),
        _ => false,
    }
}

pub fn show(ui: &mut Ui, t: &I18n, session: &Session, v: &mut View, set: &TermSettings, size: egui::Vec2, id: egui::Id, bell: bool) -> (Response, Did) {
    let mut did = Did::default();
    let th = theme(session.host.as_ref().map(|h| h.theme_id.as_str()).filter(|t| !t.is_empty()).unwrap_or(&set.default_theme_id));
    let font = font(set, v.zoom);
    let (cw, ch) = ui.ctx().fonts_mut(|f| (f.glyph_width(&font, 'M'), (f.row_height(&font) * set.line_height).round()));
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let r = ui.interact(rect, id, Sense::click_and_drag());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Terminal, true, format!("Terminal {}", session.title)));
    let area = rect.shrink(6.0);
    let (rows, cols) = (((area.height() / ch) as u16).max(2), ((area.width() / cw) as u16).max(10));
    session.resize(rows, cols);

    let simple = set.key_mode == "simple";
    let focused = r.has_focus();
    let mut st = lock(&session.s);
    let open = st.status == Status::Open;
    let len = st.p.screen().scrollback_len();
    v.follow(st.scrolled, len);
    let top = len - v.back;
    let s = st.p.screen();
    let (mouse, enc, alt, app) = (s.mouse_protocol_mode(), s.mouse_protocol_encoding(), s.alternate_screen(), s.application_cursor());
    let at = |p: egui::Pos2| ((((p.y - area.top()) / ch).max(0.0) as u16).min(rows - 1), (((p.x - area.left()) / cw).max(0.0) as u16).min(cols - 1));

    // Mouse
    let (mods, hover) = ui.input(|i| (i.modifiers, i.pointer.latest_pos().filter(|p| rect.contains(*p))));
    let to_server = mouse != Mouse::None && !mods.shift && open;
    if r.contains_pointer() {
        ui.ctx().set_cursor_icon(if to_server { CursorIcon::Default } else { CursorIcon::Text });
        let d = ui.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta.y));
        v.wheel += if mods.ctrl { 0.0 } else { d };
        let n = (v.wheel / ch) as i32;
        v.wheel -= n as f32 * ch;
        if n != 0 {
            if let (true, Some(p)) = (to_server, hover) {
                let (y, x) = at(p);
                (0..n.unsigned_abs()).for_each(|_| did.input.extend(mouse_bytes(enc, if n > 0 { 64 } else { 65 }, x, y, true)));
            } else if alt {
                (0..n.unsigned_abs()).for_each(|_| did.input.extend(key_bytes(if n > 0 { Key::ArrowUp } else { Key::ArrowDown }, Modifiers::NONE, app).expect("arrows have bytes")));
            } else {
                v.back = (v.back as i64 + i64::from(n)).clamp(0, len as i64) as usize;
            }
        }
    }
    if r.is_pointer_button_down_on() && ui.input(|i| i.pointer.any_pressed()) {
        r.request_focus();
    }
    if to_server {
        let buttons = [(PointerButton::Primary, 0), (PointerButton::Middle, 1), (PointerButton::Secondary, 2)];
        if let Some(p) = hover {
            let c = at(p);
            for (b, n) in buttons {
                if ui.input(|i| i.pointer.button_pressed(b)) && r.contains_pointer() {
                    v.pressed = Some(n);
                    did.input.extend(mouse_bytes(enc, n, c.1, c.0, true));
                }
            }
            if c != v.cell && (mouse == Mouse::AnyMotion || mouse == Mouse::ButtonMotion && v.pressed.is_some()) && r.contains_pointer() {
                did.input.extend(mouse_bytes(enc, 32 + v.pressed.unwrap_or(3), c.1, c.0, true));
            }
            v.cell = c;
        }
        if let Some(n) = v.pressed
            && ui.input(|i| !i.pointer.any_down())
        {
            v.pressed = None;
            if mouse != Mouse::Press {
                did.input.extend(mouse_bytes(enc, n, v.cell.1, v.cell.0, false));
            }
        }
    } else {
        let place = |p| {
            let (y, x) = at(p);
            (top + usize::from(y), x)
        };
        let pos = r.interact_pointer_pos();
        if let (true, Some(p)) = (r.drag_started_by(PointerButton::Primary), ui.input(|i| i.pointer.press_origin())) {
            v.sel = Some((place(p), place(p)));
        }
        if let (true, Some(p), Some(sel)) = (r.dragged_by(PointerButton::Primary), pos, &mut v.sel) {
            if p.y < area.top() {
                v.back = (v.back + 1).min(len);
            } else if p.y > area.bottom() {
                v.back = v.back.saturating_sub(1);
            }
            sel.1 = place(p);
            ui.ctx().request_repaint();
        }
        let mut chosen = r.drag_stopped_by(PointerButton::Primary);
        if let (true, Some(p)) = (r.triple_clicked(), pos) {
            let l = place(p).0;
            v.sel = Some(((l, 0), (l, cols - 1)));
            chosen = true;
        } else if let (true, Some(p)) = (r.double_clicked(), pos) {
            let (l, c) = place(p);
            let row = at(p).0;
            let s = st.p.screen_mut();
            s.set_scrollback(v.back);
            let word = |c: u16| s.cell(row, c).is_some_and(|x| x.contents().chars().any(|c| c.is_alphanumeric() || "_-./~:@%+".contains(c)));
            if word(c) {
                let a = (0..=c).rev().take_while(|c| word(*c)).last().unwrap_or(c);
                let b = (c..cols).take_while(|c| word(*c)).last().unwrap_or(c);
                v.sel = Some(((l, a), (l, b)));
                chosen = true;
            }
        } else if r.clicked() {
            v.sel = None;
        }
        if chosen && set.copy_on_select {
            did.copy = v.sel.map(|x| selected(st.p.screen_mut(), x));
        }
        if !simple && set.right_click_paste && r.secondary_clicked() {
            match v.sel.take() {
                Some(x) => did.copy = Some(selected(st.p.screen_mut(), x)),
                None => ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste),
            }
            r.request_focus();
        }
    }

    // Keyboard
    if focused {
        ui.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true }));
        let events = ui.input(|i| i.events.clone());
        let had = did.input.len();
        let mut alt_key = false;
        for e in events {
            if twice(&e, &mut alt_key) {
                continue;
            }
            let copy = |v: &mut View, st: &mut super::conn::State| v.sel.map(|x| selected(st.p.screen_mut(), x));
            match e {
                Event::Text(x) => did.input.extend(x.bytes()),
                Event::Ime(egui::ImeEvent::Commit(x)) => did.input.extend(x.bytes()),
                Event::Copy | Event::Cut if simple && v.sel.is_some() => {
                    did.copy = copy(v, &mut st);
                    v.sel = None;
                }
                Event::Copy => did.input.push(3),
                Event::Cut if !simple => did.input.push(0x18),
                // right click and Shift+Insert paste in both modes; Ctrl+V is ^V in the classic one
                Event::Paste(_) if !simple && mods.command_only() => did.input.push(0x16),
                Event::Paste(x) => did.paste = Some(x),
                Event::Key { key, pressed: true, modifiers: m, .. } => {
                    let shift_ctrl = m.ctrl && m.shift && !m.alt;
                    match key {
                        Key::C if shift_ctrl => did.copy = copy(v, &mut st),
                        Key::V if shift_ctrl => ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste),
                        Key::F if shift_ctrl || simple && m.command_only() => v.find = Some(v.find.take().unwrap_or_default()),
                        Key::Plus | Key::Equals if m.ctrl && !m.alt => v.zoom = (v.zoom + 1.0).min(16.0),
                        Key::Minus if m.ctrl && !m.alt => v.zoom = (v.zoom - 1.0).max(-6.0),
                        Key::Num0 if m.command_only() => v.zoom = 0.0,
                        Key::PageUp if m.shift_only() => v.back = (v.back + usize::from(rows) - 1).min(len),
                        Key::PageDown if m.shift_only() => v.back = v.back.saturating_sub(usize::from(rows) - 1),
                        Key::T | Key::D | Key::B if shift_ctrl => {} // the page's own shortcuts
                        Key::Tab if m.ctrl => {}
                        Key::A if simple && m.command_only() => v.sel = Some(((0, 0), (len + usize::from(rows) - 1, cols - 1))),
                        Key::Escape if simple && v.sel.is_some() => v.sel = None,
                        Key::Backspace if simple && m.command_only() => did.input.push(0x17),
                        Key::Delete if simple && m.command_only() => did.input.extend(b"\x1bd"),
                        Key::ArrowLeft if simple && m.command_only() => did.input.extend(b"\x1bb"),
                        Key::ArrowRight if simple && m.command_only() => did.input.extend(b"\x1bf"),
                        _ => did.input.extend(key_bytes(key, m, app).unwrap_or_default()),
                    }
                }
                _ => {}
            }
        }
        if did.input.len() > had {
            v.back = 0;
            v.sel = None;
        }
    }

    // Search
    if let Some(mut q) = v.find.take() {
        let mut close = false;
        let bar = Rect::from_min_size(pos2(rect.right() - 276.0, rect.top() + 6.0), vec2(268.0, 34.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(bar).id_salt((id, "find")), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let e = crate::hinted(ui, egui::TextEdit::singleline(&mut q).desired_width(190.0), t.t("ssh.term.searchPh"));
                    if focused {
                        e.request_focus();
                    }
                    if e.changed() {
                        v.found = None;
                    }
                    let go = e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if go || e.changed() {
                        v.found = search(st.p.screen_mut(), &q, v.found);
                        if let Some((l, c)) = v.found {
                            v.sel = Some(((l, c), (l, c + q.chars().count() as u16 - 1)));
                            v.back = len.saturating_sub(l.saturating_sub(usize::from(rows) / 2)).min(len);
                        } else {
                            v.sel = None; // what is marked is not what was asked for now
                        }
                    }
                    if go {
                        e.request_focus();
                    }
                    close = dh_core::ui::icon_button(ui, "X", t.t("ssh.close")).clicked() || e.has_focus() && ui.input(|i| i.key_pressed(Key::Escape));
                });
                if !q.is_empty() && v.found.is_none() {
                    ui.label(egui::RichText::new(t.tx("Nada encontrado", "Nothing found")).size(12.0).color(dh_core::theme::P.bad));
                }
            });
        });
        v.find = (!close).then_some(q);
        if close {
            r.request_focus();
        }
    }

    // Painting
    if ui.is_rect_visible(rect) {
        let paint = ui.painter_at(rect);
        paint.rect_filled(rect, 8.0, rgb(th.bg));
        let sel = v.sel.map(|(a, b)| (a.min(b), a.max(b)));
        st.p.screen_mut().set_scrollback(v.back);
        let s = st.p.screen();
        let top = len - v.back.min(len);
        for row in 0..s.size().0.get().min(rows) {
            let y = area.top() + f32::from(row) * ch;
            let line = top + usize::from(row);
            let mut c = 0;
            while c < s.size().1.get().min(cols) {
                let Some(cell) = s.cell(row, c) else { break };
                let look = |x: &vt100::Cell| (x.fgcolor(), x.bgcolor(), x.bold(), x.dim(), x.italic(), x.underline(), x.inverse());
                let (start, style, mut text) = (c, look(cell), String::new());
                // one piece of text per style; what is not ASCII goes alone so its width cannot push the rest
                while let Some(x) = s.cell(row, c).filter(|x| look(x) == style) {
                    let t = if x.has_contents() { x.contents() } else { " " };
                    let single = !t.is_ascii();
                    if single && c > start {
                        break;
                    }
                    text += t;
                    c += if x.is_wide() { 2 } else { 1 };
                    if single || c >= cols {
                        break;
                    }
                }
                let c1 = c.max(start + 1);
                c = c1;
                let (mut fg, mut bg) = (th.color(style.0, th.fg, style.2), th.color(style.1, th.bg, false));
                if style.6 {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if style.3 {
                    fg = fg.gamma_multiply(0.6);
                }
                let cells = |a: u16, b: u16| Rect::from_min_max(pos2(area.left() + f32::from(a) * cw, y), pos2(area.left() + f32::from(b) * cw, y + ch));
                if bg != rgb(th.bg) {
                    paint.rect_filled(cells(start, c1), 0.0, bg);
                }
                if let Some((a, b)) = sel.filter(|(a, b)| (a.0..=b.0).contains(&line)) {
                    let (x0, x1) = (if line == a.0 { a.1 } else { 0 }, if line == b.0 { b.1 + 1 } else { cols });
                    if x0.max(start) < x1.min(c1) {
                        paint.rect_filled(cells(x0.max(start), x1.min(c1)), 0.0, rgb(th.cursor).gamma_multiply(0.25));
                    }
                }
                if text.trim().is_empty() && !style.5 {
                    continue;
                }
                let line = if style.5 { egui::Stroke::new(1.0, fg) } else { egui::Stroke::NONE };
                let job = LayoutJob::single_section(text, egui::TextFormat { font_id: font.clone(), color: fg, italics: style.4, underline: line, ..Default::default() });
                let g = paint.layout_job(job);
                paint.galley(pos2(area.left() + f32::from(start) * cw, y + (ch - g.size().y) / 2.0), g, fg);
            }
        }
        if v.back == 0 && !s.hide_cursor() && open {
            let (cy, cx) = s.cursor_position();
            let c = Rect::from_min_size(pos2(area.left() + f32::from(cx) * cw, area.top() + f32::from(cy) * ch), vec2(cw, ch));
            let color = rgb(th.cursor);
            use vt100::CursorStyle::*;
            let style = match s.cursor_style() {
                BlinkBlock | SteadyBlock => "block",
                BlinkUnderline | SteadyUnderline => "underline",
                BlinkVerticalBar | SteadyVerticalBar => "bar",
                _ => set.cursor_style.as_str(),
            };
            let phase = ui.input(|i| i.time) % 1.2;
            if focused && set.cursor_blink {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(if phase < 0.6 { 0.6 - phase } else { 1.2 - phase }));
            }
            if !focused {
                paint.rect_stroke(c, 0.0, egui::Stroke::new(1.0, color.gamma_multiply(0.7)), egui::StrokeKind::Inside);
            } else if !set.cursor_blink || phase < 0.6 {
                cursor(&paint, c, style, color);
                if let Some(x) = s.cell(cy, cx).filter(|x| x.has_contents() && !matches!(style, "bar" | "underline")) {
                    paint.text(c.center(), egui::Align2::CENTER_CENTER, x.contents(), font.clone(), rgb(th.bg));
                }
            }
        }
        if v.back > 0 {
            let h = (rect.height() * f32::from(rows) / (len as f32 + f32::from(rows))).max(20.0);
            let y = rect.top() + (rect.height() - h) * top as f32 / len.max(1) as f32;
            paint.rect_filled(Rect::from_min_size(pos2(rect.right() - 5.0, y), vec2(3.0, h)), 2.0, P.muted);
        }
        paint.rect_stroke(rect, 8.0, egui::Stroke::new(1.0, if focused { P.line_strong } else { P.line }), egui::StrokeKind::Inside);
    }
    did.bell = std::mem::take(&mut st.p.callbacks_mut().bell) && bell;
    // the parser writes at the bottom: leave the screen as it was
    st.p.screen_mut().set_scrollback(0);
    if !open {
        did.input.clear();
        did.paste = None;
    }
    (r, did)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parser(rows: u16, cols: u16) -> vt100::Parser<Events> {
        vt100::Parser::new_with_callbacks(rows.try_into().unwrap(), cols.try_into().unwrap(), 1000, Events::default())
    }

    #[test]
    fn history_selection_and_search() {
        let mut p = parser(5, 20);
        for i in 0..50 {
            p.process(format!("linha {i}\r\n").as_bytes());
        }
        let s = p.screen_mut();
        assert_eq!(selected(s, ((9, 0), (11, 4))), "linha 9\nlinha 10\nlinha");
        assert_eq!(selected(s, ((11, 4), (9, 0))), "linha 9\nlinha 10\nlinha", "backwards is the same");
        assert_eq!(search(s, "LINHA 7", None), Some((7, 0)));
        let a = search(s, "linha 4", None).unwrap();
        assert_eq!((a.0, search(s, "linha 4", Some(a)).unwrap().0), (49, 48));
        assert_eq!(s.scrollback(), 0);
        let mut p = parser(5, 10);
        p.process("abcdefghijklmno ção\r\n".as_bytes());
        assert_eq!(selected(p.screen_mut(), ((0, 0), (2, 0))), "abcdefghijklmno ção\n", "a line that wrapped is one line");
    }

    #[test]
    fn answers_and_log() {
        let mut p = parser(5, 20);
        p.process(b"ab\x1b[6n\x1b[c");
        assert_eq!(p.callbacks().reply, b"\x1b[1;3R\x1b[?1;2c");
        let mut s = Strip::default();
        assert_eq!(s.run("\x1b[1;3") + &s.run("1mverm\x1b[0melho\x1b]0;tit") + &s.run("ulo\x07!\r\n\x1b(Bok\x1b]0;x\x1b\\."), "vermelho!\nok.");
    }

    #[test]
    fn keys_mouse_and_paste() {
        let k = |k, m| key_bytes(k, m, false).map(|b| String::from_utf8(b).unwrap());
        assert_eq!(k(Key::ArrowUp, Modifiers::NONE).unwrap(), "\x1b[A");
        assert_eq!(key_bytes(Key::ArrowUp, Modifiers::NONE, true).unwrap(), b"\x1bOA");
        assert_eq!(k(Key::ArrowLeft, Modifiers::CTRL).unwrap(), "\x1b[1;5D");
        assert_eq!(k(Key::C, Modifiers::CTRL).unwrap(), "\x03");
        assert_eq!(k(Key::F5, Modifiers::NONE).unwrap(), "\x1b[15~");
        assert_eq!(k(Key::Q, Modifiers::CTRL | Modifiers::ALT), None, "AltGr is text");
        assert_eq!(k(Key::A, Modifiers::NONE), None);
        assert_eq!(mouse_bytes(Enc::Sgr, 0, 4, 2, false), b"\x1b[<0;5;3m");
        assert_eq!(mouse_bytes(Enc::Default, 0, 4, 2, true), b"\x1b[M %#");
        assert_eq!(paste_bytes("a\r\nb\x1b[201~c", true), b"\x1b[200~a\rb[201~c\x1b[201~");
        assert_eq!(paste_bytes("\x1b[20\x1b[201~1~\tls\x03\u{9b}\n", true), b"\x1b[200~[20[201~1~\tls\r\x1b[201~", "no key hidden in the text");
        assert!(runs("ls\n", false) && !runs("ls\n", true) && !runs("ls", false) && runs("a\nb", true));
    }

    #[test]
    fn reading_the_history_while_output_arrives() {
        let mut v = View { back: 10, seen: 40, zoom: 2.0, sel: Some(((1, 0), (2, 3))), ..Default::default() };
        v.follow(45, 100);
        assert_eq!((v.back, v.seen, v.sel.is_some()), (15, 45, true));
        // the same pane connected again: its session counts from zero
        v.follow(2, 2);
        assert_eq!((v.back, v.seen, v.zoom, v.sel), (0, 2, 2.0, None));
    }

    #[test]
    fn alt_letter_is_typed_once() {
        let key = |key, modifiers| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let mut alt = false;
        let mut run = |l: &[Event]| l.iter().map(|e| twice(e, &mut alt)).collect::<Vec<_>>();
        assert_eq!(run(&[key(Key::F, Modifiers::ALT), Event::Text("f".into()), Event::Text("g".into())]), [false, true, false]);
        assert_eq!(run(&[key(Key::F, Modifiers::NONE), Event::Text("f".into())]), [false, false]);
        assert_eq!(run(&[key(Key::Q, Modifiers::ALT | Modifiers::CTRL), Event::Text("/".into())]), [false, false], "AltGr");
    }
}
