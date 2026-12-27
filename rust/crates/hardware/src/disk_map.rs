//! What the disk pages and the monitor draw alike: the card of a drive, the map of a disk and how its parts are called.
use dh_core::chart::{self, Line, Look};
use dh_core::drive::{Drive, Part, Role, State, Why};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::{Cx, motion, ui};
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};
use serde_json::Value;

/// A piece of a disk: a partition, or space that belongs to none.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub offset: u64,
    pub size: u64,
    pub part: Option<Part>,
}
impl From<Part> for Piece {
    fn from(p: Part) -> Self {
        Self { offset: p.offset, size: p.size, part: Some(p) }
    }
}

/// Under this a hole is only the alignment of the next partition.
const LEAST_HOLE: u64 = 16 << 20;

/// The disk from end to end: its partitions and, between them, what is free.
/// The frame of the logical partitions is left out when it has any: it is not a place of its own.
pub fn pieces(parts: &[Part], size: u64) -> Vec<Piece> {
    let (mut l, mut at) = (vec![], 0);
    let hole = |l: &mut Vec<Piece>, at: u64, to: u64| if to > at + LEAST_HOLE { l.push(Piece { offset: at, size: to - at, part: None }) };
    for p in parts.iter().filter(|p| p.role != Role::Extended || !parts.iter().any(|q| q.offset > p.offset && q.offset < p.offset + p.size)) {
        hole(&mut l, at, p.offset);
        at = at.max(p.offset + p.size);
        l.push(p.clone().into());
    }
    hole(&mut l, at, size);
    l
}

/// The same from the answer of the engine to `inspect`: the only source for the file of an image. `number` is the place in the table.
pub fn of_engine(info: &Value) -> Vec<Piece> {
    let (text, n) = (|v: &Value| v.as_str().unwrap_or("").to_string(), |v: &Value| v.as_u64().unwrap_or(0));
    let sector = n(&info["sector_size"]).max(1);
    info["layout"].as_array().into_iter().flatten().map(|p| {
        let (offset, size) = (n(&p["start_lba"]) * sector, n(&p["size"]));
        let id = text(&p["type_id"]);
        let role = match id.strip_prefix("0x") {
            Some(h) => Role::of(None, u64::from_str_radix(h, 16).ok()),
            None => Role::of(Some(&id), None),
        };
        Piece { offset, size, part: (text(&p["kind"]) != "unallocated").then(|| Part { number: n(&p["index"]) as u32, offset, size, role, active: p["boot"] == true, name: text(&p["name"]), label: text(&p["label"]), fs: text(&p["fs"]), ..Default::default() }) }
    }).collect()
}

pub fn role_name(t: &I18n, r: Role) -> &str {
    t.t(match r {
        Role::Esp => "rescue.part.role.esp",
        Role::Msr => "rescue.part.role.msr",
        Role::Recovery => "rescue.part.role.recovery",
        Role::Basic => "rescue.part.role.basic",
        Role::Dynamic => "rescue.part.role.dynamic",
        Role::Spaces => "rescue.part.role.spaces",
        Role::Linux => "rescue.part.role.linux",
        Role::Extended => "rescue.part.role.extended",
        Role::Unknown => "rescue.part.role.unknown",
    })
}
/// What a person calls it: its letter and its name; without them, what it is for.
pub fn title(t: &I18n, p: &Piece) -> String {
    let Some(p) = &p.part else { return t.t("rescue.map.free").into() };
    let label = if p.windows && p.label.is_empty() { "Windows" } else { &p.label };
    match p.letter {
        Some(l) => format!("{l}:  {label}").trim_end().into(),
        None if p.role != Role::Basic => role_name(t, p.role).into(),
        None if !label.is_empty() => label.into(),
        None => role_name(t, p.role).into(),
    }
}
/// The kind of a piece, as in the legend.
fn kind<'a>(t: &'a I18n, p: &Piece) -> (Color32, &'a str) {
    match &p.part {
        None => (P.line_strong, t.t("rescue.map.free")),
        Some(p) if p.windows => (P.sky, "Windows"),
        Some(p) => (match p.role {
            Role::Basic => P.teal,
            Role::Esp => P.peach,
            Role::Recovery => P.violet,
            Role::Linux => P.rose,
            _ => P.faint,
        }, role_name(t, p.role)),
    }
}

/// As wide as its share of the disk, but never too small to see and to click.
fn widths(l: &[Piece], room: f32) -> Vec<f32> {
    let least: Vec<f32> = l.iter().map(|p| if p.part.is_some() { 44.0 } else { 28.0 }).collect();
    let need: f32 = least.iter().sum();
    if need >= room {
        return least.iter().map(|w| w * room / need).collect();
    }
    // what would be too small gets the least, and the others share what is left; that may make another one too small
    let mut small = vec![false; l.len()];
    loop {
        let left = room - least.iter().zip(&small).filter(|x| *x.1).map(|x| x.0).sum::<f32>();
        let all: f64 = l.iter().zip(&small).filter(|x| !x.1).map(|x| x.0.size as f64).sum::<f64>().max(1.0);
        let w: Vec<f32> = l.iter().zip(&least).zip(&small).map(|((p, m), s)| if *s { *m } else { (p.size as f64 / all) as f32 * left }).collect();
        if w.iter().zip(&least).all(|(w, m)| *w >= m - 0.01) {
            return w;
        }
        small.iter_mut().zip(w.iter().zip(&least)).for_each(|(s, (w, m))| *s |= *w < m - 0.01);
    }
}

pub const MAP: f32 = 66.0;
/// The disk drawn from the first sector to the last. `on`: the start of the chosen piece. Gives the one that was clicked.
pub fn map(ui: &mut Ui, t: &I18n, l: &[Piece], on: Option<u64>, choose: bool) -> Option<u64> {
    const GAP: f32 = 3.0;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), MAP), Sense::hover());
    let mut clicked = None;
    let mut x = r.left();
    for (p, w) in l.iter().zip(widths(l, r.width() - GAP * l.len().saturating_sub(1) as f32)) {
        let at = Rect::from_min_size(pos2(x, r.top()), vec2(w, MAP));
        x += w + GAP;
        let resp = ui.interact(at, ui.scope_id().with(("piece", p.offset, p.part.is_some())), if choose { Sense::click() } else { Sense::hover() });
        let (chosen, name) = (on == Some(p.offset), title(t, p));
        let (tint, what) = kind(t, p);
        let used = p.part.as_ref().and_then(|x| x.free).map(|f| 1.0 - f as f64 / p.size.max(1) as f64);
        let size = t.bytes(p.size as f64);
        let free = p.part.as_ref().and_then(|x| x.free).map(|f| t.tx("{n} livres", "{n} free").replace("{n}", &t.bytes(f as f64)));
        let fs = p.part.as_ref().map_or("", |x| x.fs.as_str());
        let second = if fs.is_empty() { size.clone() } else { format!("{fs} · {size}") };
        let full = [name.as_str(), if what == name { "" } else { what }, &second, free.as_deref().unwrap_or("")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
        resp.widget_info(|| WidgetInfo::selected(if choose { egui::Role::Button } else { egui::Role::Label }, true, chosen, &full));
        if resp.clicked() {
            clicked = Some(p.offset);
        }
        if !ui.is_rect_visible(at) {
            continue;
        }
        let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::FAST).max(f32::from(u8::from(chosen)));
        let round = CornerRadius::same(8);
        let inside = |to: Rect| ui.painter().with_clip_rect(ui.clip_rect().intersect(to));
        ui.painter().rect_filled(at, round, P.bg);
        if p.part.is_some() {
            ui.painter().rect_filled(at, round, tint.gamma_multiply(0.12 + 0.08 * hot));
            if let Some(u) = used {
                inside(at.with_max_x(at.left() + at.width() * u.clamp(0.0, 1.0) as f32)).rect_filled(at, round, tint.gamma_multiply(0.18 + 0.06 * hot));
            }
            inside(at.with_max_y(at.top() + 4.0)).rect_filled(at, round, tint);
        } else {
            let p = inside(at.shrink(1.5));
            let mut x = at.left() - MAP;
            while x < at.right() {
                p.line_segment([pos2(x, at.bottom()), pos2(x + MAP, at.top())], Stroke::new(1.0, P.line.lerp_to_gamma(P.line_strong, hot)));
                x += 9.0;
            }
        }
        let edge = if resp.has_focus() { P.corona } else if chosen { if p.part.is_some() { tint } else { P.soft } } else { P.line.lerp_to_gamma(P.line_strong, hot) };
        ui.painter().rect_stroke(at, round, Stroke::new(if chosen { 1.6 } else { 1.0 }, edge), StrokeKind::Inside);
        // what does not fit is in the hint; a text is only cut where enough of it stays to say something
        let room = w - 20.0;
        let lay = |s: &str, font: FontId, color: Color32| Some(ui::text_in(ui, s, font, color, room, 1)).filter(|g| !s.is_empty() && room > 0.0 && (room >= 76.0 || !g.elided));
        let bold = |s: &str| lay(s, theme::semibold(12.5), P.strong);
        let small = |s: &str| lay(s, FontId::proportional(11.5), P.soft);
        let letter = p.part.as_ref().and_then(|x| x.letter).map_or(String::new(), |l| format!("{l}:"));
        let mut y = at.top() + 11.0;
        for g in [bold(&name).or_else(|| bold(&letter)), small(&second), small(free.as_deref().unwrap_or(""))].into_iter().flatten() {
            let h = g.size().y;
            ui.painter().galley(pos2(at.left() + 10.0, y), g, P.soft);
            y += h + 2.0;
        }
        resp.on_hover_text_at_pointer(full.replace(", ", "\n"));
    }
    clicked
}

/// The colours of the map, only the ones that are in it. For the right end of a line.
pub fn legend(ui: &mut Ui, t: &I18n, l: &[Piece]) {
    let mut seen: Vec<(Color32, &str)> = vec![];
    for k in l.iter().map(|p| kind(t, p)) {
        if !seen.iter().any(|s| s.1 == k.1) {
            seen.push(k);
        }
    }
    for (tint, name) in seen.into_iter().rev() {
        ui.label(egui::RichText::new(name).size(11.5).color(P.muted));
        let (r, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
        ui.painter().rect_filled(r, 2.5, tint);
        ui.add_space(6.0);
    }
}

/// Bytes in steps of 1000, as the makers of drives count: what the box says.
pub fn thousands(t: &I18n, bytes: u64) -> String {
    let (mut v, mut n) = (bytes as f64, 0);
    while v >= 999.5 && n < 5 {
        (v, n) = (v / 1000.0, n + 1);
    }
    let v = (v * 10.0).round() / 10.0;
    format!("{} {}", t.num(v, usize::from(v < 100.0 && v.fract() != 0.0)), ["B", "KB", "MB", "GB", "TB", "PB"][n])
}
pub fn speed(t: &I18n, v: Option<f64>) -> String {
    v.map_or("--".into(), |v| format!("{}/s", if v < 1000.0 { "0 KB".into() } else { thousands(t, v as u64) }))
}
/// "C:  D:  ·  NVMe  ·  1 TB"
pub fn line(t: &I18n, d: &Drive) -> String {
    [d.letters(), d.bus.into(), d.size.map(|s| thousands(t, s)).unwrap_or_default()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ·  ")
}
/// The state in a few words, with what decided it.
pub fn word(t: &I18n, d: &Drive) -> String {
    let (s, why) = d.state();
    match why.first() {
        _ if !d.asked && d.smart.is_none() && d.used.is_none() => t.tx("Lendo a saúde...", "Reading its health...").into(),
        Some(w) if s != State::Healthy => format!("{}  ·  {}", s.word(t), w.text(t)),
        _ => s.word(t).into(),
    }
}
/// Whether it is as hot as its limits say, and those limits in words.
pub fn heat(t: &I18n, d: &Drive) -> (State, String) {
    let (warm, hot) = d.limits();
    let s = match d.temp {
        None => State::Unknown,
        Some(v) if v >= hot => State::Failing,
        Some(v) if v >= warm => State::Attention,
        _ => State::Healthy,
    };
    let from = if d.own_limits() { t.tx("limites do próprio disco", "limits of the drive itself") } else { t.tx("limites usuais para este tipo de disco", "usual limits for this kind of drive") };
    (s, format!("{} {} °C, {} {} °C ({from})", t.tx("Quente a partir de", "Hot from"), t.num(warm.into(), 0), t.tx("crítico a partir de", "critical from"), t.num(hot.into(), 0)))
}
/// What to do about it, when there is something to do.
pub fn advice(t: &I18n, d: &Drive) -> Option<&'static str> {
    let (s, why) = d.state();
    match s {
        State::Failing => Some(t.tx("Copie seus arquivos agora.", "Copy your files now.")),
        State::Attention if why.first() == Some(&Why::Hot) => Some(t.tx("Melhore a ventilação do gabinete.", "Give the case more air.")),
        State::Attention => Some(t.tx("Mantenha um backup em dia.", "Keep a backup up to date.")),
        _ => None,
    }
}

/// The ring of a drive: the life that is left, in the colour of its state. One that does not count its life has its icon there,
/// never a number that it did not give.
pub fn health_ring(ui: &mut Ui, t: &I18n, d: &Drive, r: Rect, hot: f32) {
    let c = d.state().0.color();
    match d.life() {
        Some(l) => {
            let mut at = ui.new_child(UiBuilder::new().id_salt("ring").max_rect(r));
            ui::ring(&mut at, r.height(), Some(f32::from(l) / 100.0), c, t.tx("Vida restante", "Life left"), &format!("{l}%"));
            if r.height() > 90.0 {
                ui.painter().text(r.center() + vec2(0.0, 21.0), Align2::CENTER_CENTER, t.tx("de vida", "life left"), FontId::proportional(11.0), P.muted);
            } else if r.height() > 60.0 {
                ui.painter().text(r.center() + vec2(0.0, 13.0), Align2::CENTER_CENTER, t.tx("vida", "life"), FontId::proportional(9.5), P.muted);
            }
        }
        None => ui::glyph_at(ui, if d.table == IMAGE { "Disc" } else { "HardDrive" }, c, r.shrink(3.0), hot),
    }
}
/// In `Drive::table`: it is the file of an image and not a drive. `serial` is then the folder that it is in.
pub const IMAGE: &str = "img";

/// How tall the card of a drive is, whole and short.
pub const CARD: f32 = 186.0;
pub const SHORT: f32 = 84.0;
/// A drive as something to choose: what it is, how it is, how hot, how long at work and what it is doing now. The short one says
/// the same in little room, for a PC with many drives.
pub fn drive_card(ui: &mut Ui, cx: &Cx, d: &Drive, on: bool, whole: bool) -> Response {
    let t = cx.t;
    let (state, image) = (d.state().0, d.table == IMAGE);
    let smart = d.smart.clone().unwrap_or_default();
    let warm = heat(t, d).0;
    let (alert, tint) = if warm >= State::Attention { ("AlertTriangle", warm.color()) } else { ("Thermometer", P.teal) };
    let numbers = [
        (alert, tint, d.temp.map_or("--".into(), |v| format!("{} °C", t.num(v.into(), 0))), t.tx("Temperatura", "Temperature")),
        ("Clock", P.teal, smart.hours.map_or("--".into(), |h| format!("{} h", t.num(h as f64, 0))), t.tx("Tempo ligado", "Time on")),
        ("Edit3", P.teal, smart.written.map_or("--".into(), |b| thousands(t, b)), t.tx("Dados gravados", "Data written")),
        ("Activity", P.teal, speed(t, d.read.zip(d.write).map(|(r, w)| r + w)), t.tx("Lendo e gravando agora", "Reading and writing now")),
    ];
    let how = if image { t.tx("Arquivo de imagem", "Image file").into() } else { word(t, d) };
    motion::staged(ui, |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), if whole { CARD } else { SHORT }), Sense::click());
        let enabled = ui.is_enabled();
        resp.widget_info(|| WidgetInfo::selected(egui::Role::Button, enabled, on, format!("{}, {}, {how}, {}", d.model, d.letters(), numbers[0].2)));
        if !ui.is_rect_visible(r) {
            return resp;
        }
        const CELL: f32 = 94.0;
        // in little room the whole name is worth more than the hours and what was written
        let cols = if r.width() < 460.0 { 1 } else { 2 };
        let hot = ui::surface(ui, r, &resp, P.teal, on);
        let size = if whole { 62.0 } else { 52.0 };
        let g = Rect::from_min_size(r.min + vec2(16.0, if whole { 15.0 } else { 16.0 }), Vec2::splat(size));
        health_ring(ui, t, d, g, hot);
        let left = g.right() + 14.0;
        let right = r.right() - 16.0 - if whole || image { 0.0 } else { CELL * cols as f32 + 10.0 };
        // the mark is beside the name or, on the short card, beside the last line; an image has the button that closes it there
        let mark = if d.windows() { "Windows" } else if d.efi() { "EFI" } else { "" };
        let mut used = if image { 28.0 } else { 0.0 };
        if !mark.is_empty() {
            let m = ui::text_in(ui, mark, theme::medium(10.5), P.soft, 90.0, 1);
            let at = Rect::from_min_size(pos2(right - m.size().x - 12.0, if whole { r.top() + 15.0 } else { g.bottom() - 15.0 }), m.size() + vec2(12.0, 5.0));
            ui.painter().rect(at, 6.0, P.raised, Stroke::new(1.0, P.line_strong), StrokeKind::Inside);
            ui.painter().galley(at.min + vec2(6.0, 2.5), m, P.soft);
            used = at.width() + 8.0;
        }
        let room = |here: bool| right - left - if here { used } else { 0.0 };
        let name = ui::text_in(ui, &d.model, theme::semibold(15.0), P.strong, room(whole || image), 1);
        // in little room the reason alone: the colour and the icon already say how it is
        let how = ui::text_in(ui, if whole { &how } else { how.rsplit("  ·  ").next().unwrap_or(&how) }, theme::medium(12.5), P.text, room(false) - 16.0, 1);
        let what = ui::text_in(ui, &if image && !whole { d.serial.clone() } else { line(t, d) }, FontId::proportional(12.0), P.muted, room(!whole && !image), 1);
        let mut y = g.center().y - (name.size().y + how.size().y + what.size().y + 7.0) / 2.0;
        for (i, x) in [name, how, what].into_iter().enumerate() {
            let h = x.size().y;
            let lead = if i == 1 { 16.0 } else { 0.0 };
            if i == 1 && state >= State::Attention {
                ui::icon_at(ui, "AlertTriangle", pos2(left + 5.0, y + h / 2.0), 12.0, state.color());
            } else if i == 1 {
                ui.painter().circle_filled(pos2(left + 4.0, y + h / 2.0), 3.5, state.color());
            }
            ui.painter().galley(pos2(left + lead, y), x, P.text);
            y += h + 3.5;
        }
        if image {
            if whole {
                let at = pos2(r.left() + 16.0, r.top() + 96.0);
                ui::icon_at(ui, "Folder", at + vec2(8.0, 9.0), 15.0, P.teal);
                let g = ui::text_in(ui, &d.serial, FontId::proportional(12.5), P.soft, r.width() - 58.0, 3);
                ui.painter().galley(at + vec2(26.0, 0.0), g, P.soft);
            }
            return resp;
        }
        let hint = if on { t.tx("Clique para ver a saúde completa", "Click to see the complete health") } else { t.tx("Clique para escolher este disco", "Click to choose this disk") };
        if !whole {
            for (i, (icon, tint, value, _)) in numbers.iter().enumerate().filter(|(i, _)| cols == 2 || *i == 0 || *i == 3).map(|(i, x)| (i * cols / 2, x)) {
                let at = pos2(right + 10.0 + CELL * (i % cols) as f32, g.center().y + if i < cols { -13.0 } else { 13.0 });
                ui::icon_at(ui, icon, at + vec2(6.0, 0.0), 13.0, *tint);
                let v = ui::text_in(ui, value, theme::mono(12.5), P.strong, CELL - 18.0, 1);
                ui.painter().galley(at + vec2(17.0, -v.size().y / 2.0), v, P.strong);
            }
            let all = std::iter::once(word(t, d)).chain(numbers.iter().map(|(_, _, value, name)| format!("{name}: {value}"))).chain([hint.into()]);
            return resp.on_hover_text_at_pointer(all.collect::<Vec<_>>().join("\n"));
        }
        let (x, wide) = (r.left() + 16.0, r.width() - 32.0);
        for (i, (icon, tint, value, name)) in numbers.iter().take(3).enumerate() {
            let at = pos2(x + wide * i as f32 / 3.0, r.top() + 92.0);
            ui::icon_at(ui, icon, at + vec2(7.0, 10.0), 14.0, *tint);
            let v = ui::text_in(ui, value, theme::mono(16.0), P.strong, wide / 3.0 - 26.0, 1);
            ui.painter().galley(at + vec2(21.0, 0.0), v, P.strong);
            let n = ui::text_in(ui, name, FontId::proportional(11.5), P.muted, wide / 3.0 - 26.0, 1);
            ui.painter().galley(at + vec2(21.0, 20.0), n, P.muted);
        }
        ui.painter().hline(x..=r.right() - 16.0, r.top() + 131.0, Stroke::new(1.0, P.line));
        let live = Rect::from_min_max(pos2(x, r.top() + 138.0), r.max - vec2(16.0, 9.0));
        moving(ui, cx, d, live, &resp);
        // over the lines the hint is about them
        if resp.hover_pos().is_some_and(|p| p.y < live.top()) { resp.on_hover_text_at_pointer(hint) } else { resp }
    })
}
/// The same work with room to follow it.
pub fn activity(ui: &mut Ui, cx: &Cx, d: &Drive, tall: f32) {
    motion::staged(ui, |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
        let name = cx.t.tx("Agora", "Now");
        resp.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, format!("{name}: {} / {}", speed(cx.t, d.read), speed(cx.t, d.write))));
        ui.painter().add(ui::plate(r, P.card, P.line));
        moving(ui, cx, d, Rect::from_min_max(r.min + vec2(17.0, 14.0), r.max - vec2(17.0, 15.0)), &resp);
    });
}

/// What the drive reads and writes, in numbers and as two lines that glide.
fn moving(ui: &mut Ui, cx: &Cx, d: &Drive, r: Rect, over: &Response) {
    let (t, reads, writes) = (cx.t, P.teal, P.peach);
    let mut x = r.left();
    for (tint, name, v) in [(reads, t.tx("Lendo", "Reading"), d.read), (writes, t.tx("Gravando", "Writing"), d.write)] {
        ui.painter().circle_filled(pos2(x + 4.0, r.top() + 8.0), 3.0, tint);
        let g = ui::text_in(ui, &format!("{name} {}", speed(t, v)), theme::mono(11.0), P.soft, r.width() / 2.0 - 20.0, 1);
        ui.painter().galley(pos2(x + 14.0, r.top() + 8.0 - g.size().y / 2.0), g, P.soft);
        x += (r.width() / 2.0).min(190.0);
    }
    let now = cx.sensors.now();
    let [read, write] = cx.sensors.shared.lock().unwrap_or_else(|e| e.into_inner()).1.drive(d.number);
    let say = |v: f32| speed(t, Some(v.into()));
    // with room, the number of the top of the scale is written over the lines
    let gap = if r.height() > 80.0 { 32.0 } else { 18.0 };
    chart::paint(ui, r.with_min_y(r.top() + gap), over, t, &Look { now, seconds: 60.0, least: Some(1e6), limit: None, axis: false, say: &say }, &[Line { samples: read, tint: reads }, Line { samples: write, tint: writes }]);
}

/// The shape of a card that is still coming.
pub fn ghost(ui: &mut Ui, whole: bool) {
    ui::skeleton(ui, vec2(ui.available_width(), if whole { CARD } else { SHORT }));
}

/// The least width of a cell for `cells`, so that `count` of them fill their lines in `wide`: 3 and 3, and not 5 and 1.
fn even(wide: f32, min: f32, count: usize) -> f32 {
    let all = wide + 10.0;
    let fit = ((all / (min + 10.0)) as usize).max(1);
    if count > fit { all / count.div_ceil(count.div_ceil(fit)) as f32 - 10.5 } else { min }
}
/// `ui::grid` with even lines, whose cells arrive one after the other.
pub fn cells(ui: &mut Ui, min: f32, count: usize, mut cell: impl FnMut(&mut Ui, usize)) {
    let min = even(ui.available_width(), min, count);
    ui::grid(ui, min, count, |ui, i| motion::staged(ui, |ui| cell(ui, i)));
}

/// One big number with its name, for the pages that show everything.
pub fn number(ui: &mut Ui, icon: &'static str, tint: Color32, name: &str, value: &str, detail: &str) -> Response {
    ui::metric(ui, ui::Metric { icon, tint, label: name, value, detail, level: None, alarm: false, link: false })
}

/// A dashed arrow from a thing to what it will replace.
pub fn arrow(ui: &mut Ui, tall: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(34.0, tall), Sense::hover());
    let (a, b) = (r.left_center() + vec2(5.0, 0.0), r.right_center() - vec2(5.0, 0.0));
    ui.painter().extend(Shape::dashed_line(&[a, b - vec2(4.0, 0.0)], Stroke::new(1.5, P.faint), 4.0, 3.0));
    ui.painter().add(Shape::line(vec![b + vec2(-6.0, -5.0), b, b + vec2(-6.0, 5.0)], Stroke::new(1.5, P.soft)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;

    fn part(offset: u64, size: u64, role: Role) -> Part {
        Part { number: 1, offset, size, role, ..Default::default() }
    }

    #[test]
    fn holes_between_partitions() {
        const G: u64 = 1 << 30;
        let l = pieces(&[part(1 << 20, G, Role::Esp), part(3 * G, G, Role::Basic)], 10 * G);
        assert_eq!(l.iter().map(|p| (p.part.is_some(), p.offset, p.size)).collect::<Vec<_>>(), [(true, 1 << 20, G), (false, G + (1 << 20), 2 * G - (1 << 20)), (true, 3 * G, G), (false, 4 * G, 6 * G)]);
        let l = pieces(&[part(1 << 20, G, Role::Basic), part(2 * G, 4 * G, Role::Extended), part(2 * G + (1 << 20), G, Role::Basic)], 6 * G);
        assert_eq!(l.iter().map(|p| p.part.is_some()).collect::<Vec<_>>(), [true, false, true, false], "the logical one and the free space of its frame");
        assert_eq!(pieces(&[part(2 * G, 4 * G, Role::Extended)], 6 * G).len(), 2, "an empty frame is a piece");
        assert_eq!(pieces(&[], G).len(), 1);
        assert_eq!(pieces(&[part(1 << 20, G, Role::Basic)], G + (2 << 20)).len(), 1, "the end of the disk is only the second table");
    }
    #[test]
    fn every_piece_can_be_clicked_and_all_fit() {
        let sizes = |l: &[u64]| l.iter().map(|s| Piece { offset: 0, size: *s, part: Some(part(0, *s, Role::Basic)) }).collect::<Vec<_>>();
        let w = widths(&sizes(&[100, 16, 930_000, 700]), 1000.0);
        assert_eq!((w[0], w[1], w[3]), (44.0, 44.0, 44.0));
        assert!((w.iter().sum::<f32>() - 1000.0).abs() < 0.1);
        // pinning one makes the next one too small
        let w = widths(&sizes(&[1, 60, 60, 60, 1000]), 400.0);
        assert!((w.iter().sum::<f32>() - 400.0).abs() < 0.1 && w.iter().all(|w| *w >= 43.9), "{w:?}");
        // more pieces than fit: all smaller, none outside
        let w = widths(&sizes(&[5; 40]), 600.0);
        assert!((w.iter().sum::<f32>() - 600.0).abs() < 0.1 && w.iter().all(|w| (w - 15.0).abs() < 0.1));
        assert!(widths(&[], 100.0).is_empty());
        let half = [Piece { offset: 0, size: 500, part: Some(part(0, 500, Role::Basic)) }, Piece { offset: 500, size: 500, part: None }];
        assert_eq!(widths(&half, 1000.0), [500.0, 500.0]);
    }
    #[test]
    fn names_of_the_pieces() {
        let t = I18n::new(Lang::Pt);
        let p = |f: &dyn Fn(&mut Part)| {
            let mut x = part(0, 1, Role::Basic);
            f(&mut x);
            title(&t, &x.into())
        };
        assert_eq!(p(&|x| (x.letter, x.windows) = (Some('C'), true)), "C:  Windows");
        assert_eq!(p(&|x| (x.letter, x.label) = (Some('D'), "Jogos".into())), "D:  Jogos");
        assert_eq!(p(&|x| x.letter = Some('E')), "E:");
        assert_eq!((p(&|x| x.role = Role::Esp), p(&|x| x.label = "Fotos".into()), p(&|_| ())), ("Partição EFI".into(), "Fotos".into(), "Dados".into()));
        assert_eq!(title(&t, &Piece { offset: 0, size: 1, part: None }), "Não alocado");
    }
    #[test]
    fn the_map_of_an_image_comes_from_the_engine() {
        let v = serde_json::json!({ "sector_size": 512, "layout": [
            { "kind": "unallocated", "start_lba": 34, "size": 1000 },
            { "kind": "ntfs", "index": 1, "start_lba": 2048, "size": 1 << 20, "type_id": "0x07", "fs": "NTFS", "label": "X", "boot": true, "name": "" },
            { "kind": "fat", "index": 2, "start_lba": 9999, "size": 5, "type_id": "C12A7328-F81F-11D2-BA4B-00A0C93EC93B", "fs": "FAT32", "label": "", "boot": false, "name": "EFI" }] });
        let l = of_engine(&v);
        assert_eq!((l.len(), l[0].part.is_none(), l[1].offset), (3, true, 1 << 20));
        assert_eq!(l[1].part.as_ref().map(|p| (p.number, p.role, p.active, p.label.as_str())), Some((1, Role::Basic, true, "X")));
        assert_eq!(l[2].part.as_ref().map(|p| p.role), Some(Role::Esp));
        assert!(of_engine(&Value::Null).is_empty());
    }
    #[test]
    fn no_card_alone_on_a_line() {
        let per = |wide: f32, min: f32, count: usize| ((wide + 10.0) / (even(wide, min, count) + 10.0)) as usize;
        assert_eq!([4, 5, 6, 7, 8, 9, 10, 11].map(|n| per(1020.0, 190.0, n).min(n)), [4, 5, 3, 4, 4, 5, 5, 4]);
        assert_eq!((per(1600.0, 190.0, 6), per(150.0, 190.0, 6), per(400.0, 190.0, 1)), (8, 1, 2));
    }
    #[test]
    fn sizes_as_on_the_box() {
        let t = I18n::new(Lang::Pt);
        assert_eq!([1_000_204_886_016, 1_024_209_543_168, 1_920_000_000_000, 512_110_190_592, 71_419_999_000_000, 999_999, 0].map(|b| thousands(&t, b)), ["1 TB", "1 TB", "1,9 TB", "512 GB", "71,4 TB", "1 MB", "0 B"]);
        assert_eq!((speed(&t, None), speed(&t, Some(3.0)), speed(&t, Some(12_340_000.0))), ("--".into(), "0 KB/s".into(), "12,3 MB/s".into()));
    }
    #[test]
    fn a_drive_in_words() {
        let t = I18n::new(Lang::Pt);
        let d = Drive { model: "X".into(), bus: "USB", asked: true, size: Some(2_000_000_000_000), temp: Some(61.0), ..Default::default() };
        assert_eq!((line(&t, &d), word(&t, &d)), ("USB  ·  2 TB".into(), "Sem leitura  ·  O adaptador esconde a saúde".into()));
        assert_eq!((heat(&t, &d).0, advice(&t, &d)), (State::Attention, None));
        assert_eq!(word(&t, &Drive::default()), "Lendo a saúde...");
        let worn = Drive { used: Some(95), asked: true, ..d };
        assert_eq!((word(&t, &worn), advice(&t, &worn)), ("Atenção  ·  95% da vida útil já foi usada".into(), Some("Mantenha um backup em dia.")));
    }
}
