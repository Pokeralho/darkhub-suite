//! What the person changes over the theme, and a small desktop that shows it before it is on the real one.
use desk_model::custom::{self, Clock, Custom, SETS, Set};
use desk_model::files::{Config, Pace};
use desk_model::games::{COUNT, Games, Size};
use desk_model::options::{self, Ask, Of};
use desk_model::sections::{self, Section, When};
use desk_model::shell::{Edge, Item, Kind, Layout, Surface, WIDGETS, Widget};
use desk_model::theme::Theme;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_games::Game;
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Label, Rect, RichText, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2};
use std::sync::LazyLock;

/// The only theme that ships: the drawings here are of it. The desktop itself reads the file.
static ECLIPSE: LazyLock<Theme> = LazyLock::new(|| Theme::read(include_str!("../../../desk/themes/pokeralho.eclipse/darkhub-theme.json")).unwrap_or_default());
/// Colours ready to be chosen. The first two are of the theme.
const COLOURS: [(&str, [u8; 3], &str, &str); 8] = [
    ("", [200, 49, 69], "Vermelho", "Red"),
    ("ivory", [240, 232, 212], "Marfim", "Ivory"),
    ("#3b82f6", [59, 130, 246], "Azul", "Blue"),
    ("#06b6d4", [6, 182, 212], "Ciano", "Cyan"),
    ("#22c55e", [34, 197, 94], "Verde", "Green"),
    ("#f59e0b", [245, 158, 11], "Âmbar", "Amber"),
    ("#ec4899", [236, 72, 153], "Rosa", "Pink"),
    ("#8b5cf6", [139, 92, 246], "Violeta", "Violet"),
];

/// Whether the picture that came with the theme no longer says how it is.
pub fn changed(c: &Config) -> bool {
    c.tone.starts_with('#') || c.bars != Layout::Theme || c.custom != Custom::default()
}
fn worn(c: &Config) -> Theme {
    let mut t = ECLIPSE.clone();
    t.tone(&c.tone);
    c.custom.theme(&mut t);
    t
}
/// The colour of a surface and how much it hides.
fn fill(s: &Surface) -> (&str, f32) {
    s.fill.split_once('/').map_or((&s.fill, 1.0), |(n, a)| (n, a.parse().unwrap_or(1.0)))
}

/// The corners of a picture inside a card to choose: the card has a cut on one of them, and the picture stays off it.
pub const INSIDE: CornerRadius = CornerRadius { nw: 8, ne: 18, sw: 8, se: 8 };
/// The desktop as `c` leaves it, drawn small.
pub fn mini(ui: &Ui, r: Rect, c: &Config, profile: &str, corners: CornerRadius) {
    let below = CornerRadius { nw: 0, ne: 0, ..corners };
    let t = worn(c);
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    let k = r.width() / 1920.0;
    let ink = |n: &str| t.colour(n).map_or(P.panel, |c| { let [r, g, b] = c.srgb(); Color32::from_rgb(r, g, b) });
    let (iris, corona) = (ink("iris"), ink("corona"));
    p.rect_filled(r, corners, ink("ground"));
    let place = &t.wallpaper.place;
    let (at, round) = (r.min + r.size() * egui::Vec2::from(place.landscape), place.radius * r.height());
    if c.video.is_none() {
        for n in 0..28 {
            p.circle_filled(at, round * (1.05 + 0.075 * n as f32), iris.gamma_multiply(0.012));
        }
        for n in 0..96 {
            let a = std::f32::consts::TAU * n as f32 / 96.0;
            let long = 0.08 + 0.5 * ((a * 3.0).sin() * (a * 7.0 + 0.6).cos()).abs() * t.wallpaper.live.lines;
            let d = vec2(a.cos(), a.sin()) * round;
            p.line_segment([at + d * 1.12, at + d * (1.12 + long)], Stroke::new(1.0, iris.gamma_multiply(0.75)));
        }
        p.circle(at, round * 0.95, Color32::BLACK, Stroke::new((round * 0.08).max(1.5), corona));
        p.circle_filled(at + vec2(-0.48, -0.82) * round, (round * 0.07).max(1.5), iris);
    }
    if c.widgets && c.custom.clock != Clock::Off && round > 14.0 {
        let hour = if c.custom.half_day { "3:05 PM" } else { "15:05" };
        p.text(at, Align2::CENTER_CENTER, hour, theme::display(round * if c.custom.half_day { 0.36 } else { 0.46 }), ink("strong"));
    }

    let (mut top, mut bottom) = (r.top(), r.bottom());
    // what a dock at a side takes
    let (mut left, mut right) = (r.left(), r.right());
    // on a small drawing a true bar would be a line
    let size = |v: f32| (v * k).max(v * 0.17);
    for s in c.custom.surfaces(c.bars, &t.surfaces) {
        let (name, a) = fill(&s);
        let back = ink(name).gamma_multiply(a);
        let mut icon = size(s.icon);
        if s.kind == Kind::Dock {
            let n = s.items.iter().map(|i| if i.what == "pinned" { 5 } else { usize::from(i.what != "separator" && i.what != "running") }).sum::<usize>();
            let tall = s.edge.side();
            // it is never longer than the place it has
            let room = if tall { bottom - top } else { right - left } - 8.0;
            icon = icon.min(room / (1.2 * n as f32 + 0.5));
            let (step, pad) = (icon * 1.2, icon * 0.24);
            let (long, across) = (step * n as f32 + pad, icon + pad * 2.0);
            let b = match s.edge {
                Edge::Left => Rect::from_min_size(pos2(left + size(s.float), (top + bottom - long) / 2.0), vec2(across, long)),
                Edge::Right => Rect::from_min_size(pos2(right - size(s.float) - across, (top + bottom - long) / 2.0), vec2(across, long)),
                _ => Rect::from_min_size(pos2((left + right - long) / 2.0, bottom - size(s.float) - across), vec2(long, across)),
            };
            p.rect(b, icon * 0.42, back, Stroke::new(1.0, ink("line")), StrokeKind::Inside);
            for i in 0..n {
                // one of them as it is under the mouse
                let g = if i == 3 { 1.0 + (s.magnify.to - 1.0) * 0.8 } else { 1.0 };
                let (along, big) = (pad + step * (i as f32 + 0.5) - icon * 0.1, icon * g);
                let one = match s.edge {
                    Edge::Left => Rect::from_min_size(pos2(b.left() + pad, b.top() + along - big / 2.0), egui::Vec2::splat(big)),
                    Edge::Right => Rect::from_min_size(pos2(b.right() - pad - big, b.top() + along - big / 2.0), egui::Vec2::splat(big)),
                    _ => Rect::from_min_size(pos2(b.left() + along - big / 2.0, b.bottom() - pad - big), egui::Vec2::splat(big)),
                };
                p.rect_filled(one.intersect(r), icon * 0.24, corona);
            }
            match s.edge {
                Edge::Left => left = b.right(),
                Edge::Right => right = b.left(),
                _ => bottom = b.top(),
            }
            continue;
        }
        let tall = size(s.size);
        let b = if s.edge == Edge::Top { Rect::from_min_size(pos2(r.left(), top), vec2(r.width(), tall)) } else { Rect::from_min_size(pos2(r.left(), bottom - tall), vec2(r.width(), tall)) };
        if s.edge == Edge::Top { top = b.bottom() } else { bottom = b.top() }
        if s.edge == Edge::Top {
            // thinner than the corner is round: its end follows the curve
            let e = f32::from(corners.ne);
            let x = b.right() - e;
            p.rect_filled(b.with_max_x(x), CornerRadius { nw: corners.nw, ..CornerRadius::ZERO }, back);
            let curve = (0..=6).map(|n| tall * n as f32 / 6.0).map(|y| pos2(x + (e * e - (e - y).max(0.0).powi(2)).sqrt(), b.top() + y));
            p.add(egui::Shape::convex_polygon(curve.chain([pos2(x, b.bottom()), pos2(x, b.top())]).collect(), back, Stroke::NONE));
        } else {
            p.rect_filled(b, below, back);
        }
        let y = b.center().y;
        let wide = |l: &[Item]| l.iter().map(|i| if i.what == "pinned" { icon * 6.0 } else { icon * 0.9 }).sum::<f32>();
        for (l, mut x) in [(&s.start, b.left() + 5.0), (&s.center, b.center().x - wide(&s.center) / 2.0), (&s.end, b.right() - 9.0 - wide(&s.end))] {
            for i in l {
                match i.what.as_str() {
                    "pinned" => (0..5).for_each(|n| _ = p.rect_filled(Rect::from_center_size(pos2(x + icon * (0.5 + 1.2 * n as f32), y), egui::Vec2::splat(icon * 0.72)), icon * 0.18, corona)),
                    "mark" | "launcher" => _ = p.circle_stroke(pos2(x + icon * 0.4, y), icon * 0.24, Stroke::new(1.2, corona)),
                    "separator" | "running" => {}
                    _ => _ = p.rect_filled(Rect::from_center_size(pos2(x + icon * 0.4, y), vec2(icon * 0.6, icon * 0.24)), 1.0, ink("muted")),
                }
                x += if i.what == "pinned" { icon * 6.0 } else { icon * 0.9 };
            }
        }
    }
    if c.bars == Layout::Windows {
        let b = Rect::from_min_max(pos2(r.left(), bottom - size(48.0)), r.max);
        p.rect_filled(b, below, Color32::from_gray(32));
        for n in 0..6 {
            p.rect_filled(Rect::from_center_size(b.center() + vec2(size(44.0) * (n as f32 - 2.5), 0.0), egui::Vec2::splat(size(24.0))), 1.5, Color32::from_gray(130));
        }
        bottom = b.top();
    }
    // a set that is not there any more: the first one, as on the desktop
    let found = t.profiles.iter().find(|p| p.id == profile).or_else(|| t.profiles.first().filter(|_| !profile.is_empty()));
    let Some(w) = found.filter(|_| c.widgets) else { return };
    let a = c.custom.widget_fill.unwrap_or(0.82);
    let area = Rect::from_min_max(pos2(left, top), pos2(right, bottom));
    for (w, b, games) in spots(c, &w.widgets, r, area, [at.x - round, at.y - round, at.x + round, at.y + round]) {
        let u = c.custom.widget_size * w.zoom() * k;
        let wide = b.width();
        let p = p.with_clip_rect(b.intersect(p.clip_rect()));
        p.rect(b, 14.0 * k, ink("panel").gamma_multiply(a), Stroke::new(1.0, ink("line")), StrokeKind::Inside);
        let lines: &[f32] = if games.is_some() { &[0.45] } else { &[0.45, 0.8, 0.65] };
        for (n, long) in lines.iter().enumerate() {
            p.rect_filled(Rect::from_min_size(b.min + vec2(16.0 * u, 20.0 * u + 38.0 * u * n as f32), vec2((wide - 32.0 * u) * long, (10.0 * u).max(1.0))), 1.0, if n == 0 { ink("text") } else { ink("line") });
        }
        if let Some((n, across, high, named)) = games {
            let one = (wide - 32.0 * u - 8.0 * u * (across - 1) as f32) / across as f32;
            for i in 0..n {
                let at = b.min + vec2(16.0 * u + (one + 8.0 * u) * (i % across) as f32, 40.0 * u + (high + named + 8.0) * u * (i / across) as f32);
                p.rect_filled(Rect::from_min_size(at, vec2(one, high * u)), 8.0 * u, ink("line"));
                if named > 0.0 {
                    p.rect_filled(Rect::from_min_size(at + vec2(one * 0.15, (high + 5.0) * u), vec2(one * 0.7, (8.0 * u).max(1.0))), 1.0, ink("muted"));
                }
            }
        }
    }
}
/// How many games a widget shows, how many in a line, how tall each is and the line of its name.
type Shelves = Option<(usize, usize, f32, f32)>;
/// Where each widget of the main monitor is drawn. `area`: what the bars and the dock leave of the monitor `r`.
fn spots<'a>(c: &Config, l: &'a [Widget], r: Rect, area: Rect, ring: [f32; 4]) -> Vec<(&'a Widget, Rect, Shelves)> {
    let k = r.width() / 1920.0;
    let mut down = [area.top() + 34.0 * k; 2];
    let mut foot = area.bottom() - 24.0 * k;
    let mut all = vec![];
    for w in l {
        let u = c.custom.widget_size * w.zoom() * k;
        let wide = (w.wide() * u).min(area.width());
        // the widget of games as it was chosen: its lines, and in each the pictures of that size
        let games = (w.name() == "library").then(|| {
            let g = c.custom.games_of(w);
            let n = g.many(w.number("show", 4));
            // a pinned one that left the library takes no place; before the library is read, all of them count
            let all = dh_games::library_now();
            let here = |p: &String| !g.hidden.contains(p) && all.as_ref().is_none_or(|l| l.games.iter().any(|x| x.id == *p && !x.hidden && !x.shop.gone));
            let n = if g.only { n.min(g.pinned.iter().filter(|p| here(p)).count()) } else { n };
            let (across, high) = tiles(g.size);
            (n, across, high, if g.size == Size::Large { 18.0 } else { 0.0 })
        });
        let tall = match games {
            Some((n, across, high, named)) => 50.0 + n.div_ceil(across).max(1) as f32 * (high + named + 8.0),
            None if w.name() == "player" => 116.0,
            None => 150.0,
        } * u;
        let tall = tall.min(area.height());
        let b = if let Some(place) = &w.place {
            if !place.monitor.is_empty() {
                continue; // it is on another monitor
            }
            // counted in the units of a monitor, and brought back to the drawing
            let units = [(area.left() - r.left()) / k, (area.top() - r.top()) / k, (area.right() - r.left()) / k, (area.bottom() - r.top()) / k];
            let [x, y, x2, y2] = place.at([wide / k, tall / k], units);
            Rect::from_min_max(r.min + vec2(x, y) * k, r.min + vec2(x2, y2) * k)
        } else {
            match w.at.split(' ').next().unwrap_or_default() {
                "bottom" => {
                    let b = Rect::from_min_size(pos2(area.center().x - wide / 2.0, foot - tall), vec2(wide, tall));
                    foot = b.top() - 14.0 * k;
                    b
                }
                side => {
                    let i = usize::from(side == "right");
                    let x = if i == 1 { area.right() - 28.0 * k - wide } else { area.left() + 28.0 * k };
                    let y = custom::past(ring, [x, down[i], x + wide, down[i] + tall]);
                    down[i] = y + tall + 14.0 * k;
                    Rect::from_min_size(pos2(x, y), vec2(wide, tall))
                }
            }
        };
        let b = b.intersect(area);
        // what does not fit is not drawn over the dock
        if b.height() >= 24.0 * k && b.width() > 0.0 {
            all.push((w, b, games));
        }
    }
    all
}

/// Pictures in a line of the widget of games and how tall each is, as the desktop draws them.
fn tiles(s: Size) -> (usize, f32) {
    match s {
        Size::Small => (5, 56.0),
        Size::Medium => (4, 92.0),
        Size::Large => (3, 128.0),
    }
}

/// Something to choose by the desktop that it makes.
pub fn card(ui: &mut Ui, c: &Config, name: &str, line: &str, on: bool) -> bool {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(vec2(w, w * 9.0 / 16.0 + 48.0), Sense::click());
    let enabled = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, enabled, on, format!("{name}. {line}")));
    if !ui.is_rect_visible(r) {
        return false;
    }
    let hot = ui::surface(ui, r, &resp, P.corona, on);
    let at = Rect::from_min_size(r.min + vec2(5.0, 5.0), vec2(w - 10.0, (w - 10.0) * 9.0 / 16.0));
    mini(ui, at, c, "", INSIDE);
    let p = ui.painter();
    let a = ui::text_in(ui, name, theme::medium(13.0), P.strong, w - 24.0, 1);
    p.galley(pos2(r.left() + 12.0, at.bottom() + 7.0), a, P.strong);
    let b = ui::text_in(ui, line, FontId::proportional(12.0), ui::quiet(hot), w - 24.0, 1);
    p.galley(pos2(r.left() + 12.0, at.bottom() + 26.0), b, P.muted);
    if on {
        let c = at.right_top() + vec2(-15.0, 22.0);
        p.circle_filled(c, 10.0, P.corona);
        ui::icon_at(ui, "Check", c, 12.0, P.ink);
    }
    resp.on_hover_text(line).clicked()
}
/// Between two of a card, and not after the last one.
fn gap(ui: &mut Ui) {
    if ui.min_rect().height() > 1.0 {
        ui.add_space(8.0);
    }
}
/// A number by a slider. What it is now, when it was moved.
fn slide(ui: &mut Ui, icon: &'static str, name: &str, help: &str, now: f32, r: std::ops::RangeInclusive<f32>) -> Option<f32> {
    // a value between two steps, as the 72% of the theme, would be moved to one of them just by being drawn
    let step = |x: f32| (x * 20.0).round() / 20.0;
    let from = step(now);
    let mut v = from;
    gap(ui);
    ui::setting(ui, icon, name, help, |ui| {
        // added from the right
        ui.add_sized(vec2(44.0, 18.0), Label::new(RichText::new(format!("{:.0}%", now * 100.0)).font(theme::mono(12.5)).color(P.text)));
        ui.spacing_mut().slider_width = 180.0;
        let s = ui.add(egui::Slider::new(&mut v, r).step_by(0.05).show_value(false));
        s.widget_info(|| WidgetInfo::labeled(Role::Slider, true, name));
    });
    let v = step(v);
    (v != from).then_some(v)
}
fn flag(ui: &mut Ui, icon: &'static str, name: &str, help: &str, on: &mut bool) {
    gap(ui);
    ui::setting(ui, icon, name, help, |ui| ui::switch(ui, on, name));
}

/// A whole look at once, the colour, the ring and how much of the PC it uses.
/// `before`: what there was until everything went back to the theme, to undo it.
pub fn style(ui: &mut Ui, t: &I18n, c: &mut Config, before: &mut Option<Custom>) {
    ui::section(ui, t.tx("Estilos prontos", "Ready styles"));
    ui::help(ui, t.tx("Um clique troca a barra e a dock. Cor, anel, widgets e os seus conjuntos ficam como você deixou, e tudo pode ser ajustado depois.", "One click changes the bar and the dock. Colour, ring, widgets and your sets stay as you left them, and everything can be adjusted after."));
    ui.add_space(4.0);
    let of = Set::of(c);
    ui::grid(ui, 190.0, SETS.len(), |ui, n| {
        let s = SETS[n];
        let (name, line) = match s {
            Set::Eclipse => (t.tx("Eclipse", "Eclipse"), t.tx("O desenho do DarkHub", "The drawing of DarkHub")),
            Set::Mac => (t.tx("Como o macOS", "Like macOS"), t.tx("Barra leve e dock que cresce", "Light bar and a dock that grows")),
            Set::Gnome => (t.tx("Como o GNOME", "Like GNOME"), t.tx("Barra sólida, dock que some", "Solid bar, hidden dock")),
            Set::Kde => (t.tx("Como o KDE", "Like KDE"), t.tx("Uma barra, ícones no canto", "One bar, icons at the side")),
            Set::Eleven => (t.tx("Como o Windows 11", "Like Windows 11"), t.tx("Uma barra, ícones no meio", "One bar, icons in the middle")),
            Set::Bare => (t.tx("Mínimo", "Minimal"), t.tx("Só uma dock pequena", "Only a small dock")),
            Set::Theirs => (t.tx("Barra do Windows", "Bar of Windows"), t.tx("Só papel de parede e widgets", "Only wallpaper and widgets")),
        };
        let mut as_it = c.clone();
        s.wear(&mut as_it);
        if card(ui, &as_it, name, line, of == Some(s)) {
            *c = as_it;
        }
    });

    ui.add_space(16.0);
    ui::section(ui, t.tx("Cor da luz", "Colour of the light"));
    ui.add_space(4.0);
    ui::card(ui, |ui| colours(ui, t, c));

    ui.add_space(16.0);
    ui::section(ui, t.tx("Anel e relógio", "Ring and clock"));
    let video = c.video.is_some();
    if video {
        ui::help(ui, t.tx("Com um vídeo o anel não aparece, só a hora no lugar dele. Escolha um Eclipse em Papel de parede para ver o anel.", "With a video there is no ring, only the hour in its place. Choose an Eclipse in Wallpaper to see the ring."));
    }
    ui.add_space(4.0);
    ui::card(ui, |ui| {
        let u = &mut c.custom;
        if let Some(v) = slide(ui, "Expand", t.tx("Tamanho do anel", "Size of the ring"), t.tx("O desenho é refeito quando você solta.", "The drawing is made again when you let go."), u.ring, custom::RING) {
            u.ring = v;
        }
        let place = u.place.unwrap_or(ECLIPSE.wallpaper.place.landscape);
        let mut to = place;
        for (n, name) in [t.tx("Posição na horizontal", "Place from the left"), t.tx("Posição na vertical", "Place from the top")].into_iter().enumerate() {
            if let Some(v) = slide(ui, "Move", name, "", place[n], 0.1..=0.9) {
                to[n] = v;
            }
        }
        if to != place {
            u.place = Some(to);
        }
        if !video && let Some(v) = slide(ui, "Activity", t.tx("Força das linhas", "Strength of the lines"), t.tx("Quanto elas crescem com o som. Em zero ficam paradas.", "How much they grow with the sound. At zero they stay still."), u.lines, custom::LINES) {
            u.lines = v;
        }
        let line = if c.widgets { t.tx("Em todos os monitores, só no principal, ou sem ela.", "On every monitor, only on the main one, or without it.") } else { t.tx("Só aparece com Mostrar os widgets ligado, em Barra e widgets.", "It is only there with Show the widgets on, in Bar and widgets.") };
        gap(ui);
        ui::setting(ui, "Clock", t.tx("Hora dentro do anel", "Hour inside the ring"), line, |ui| {
            for (v, s) in [(Clock::Off, t.tx("Sem hora", "No hour")), (Clock::All, t.tx("Todos", "All")), (Clock::Main, t.tx("Principal", "Main"))] {
                ui::choice(ui, &mut u.clock, v, s);
            }
        });
        flag(ui, "Clock", t.tx("Relógio de 12 horas", "12-hour clock"), t.tx("3:05 PM no lugar de 15:05.", "3:05 PM in place of 15:05."), &mut u.half_day);
    });

    ui.add_space(16.0);
    ui::section(ui, t.tx("Uso do PC", "Use of the PC"));
    ui.add_space(4.0);
    ui::card(ui, |ui| {
        let line = match c.pace {
            Pace::Light => t.tx("Até 30 quadros com música e 8 em silêncio.", "Up to 30 pictures with music and 8 in silence."),
            Pace::Auto => t.tx("Mais quadros só quando toca algo. Quase para quando você se afasta.", "More pictures only when something plays. It almost stops when you leave."),
            Pace::Smooth => t.tx("60 quadros com música e 30 em silêncio. Usa mais a placa de vídeo.", "60 pictures with music and 30 in silence. It uses the graphics card more."),
        };
        ui::setting(ui, "Gauge", t.tx("Ritmo da animação", "Pace of the animation"), line, |ui| {
            for (v, s) in [(Pace::Smooth, t.tx("Fluido", "Smooth")), (Pace::Auto, t.tx("Equilibrado", "Balanced")), (Pace::Light, t.tx("Econômico", "Light"))] {
                ui::choice(ui, &mut c.pace, v, s);
            }
        });
        flag(ui, "Gamepad2", t.tx("Fechar o desenho nos jogos", "Close the drawing in games"), t.tx("Devolve ao jogo até o pouco que a imagem parada guarda. Na volta ela demora um instante para se mexer.", "Gives the game even the little that the still picture keeps. After it, the drawing takes a moment to move again."), &mut c.free);
    });
    if c.custom != Custom::default() {
        *before = None;
        ui.add_space(8.0);
        if ui::act(ui, "RotateCcw", t.tx("Voltar os ajustes ao padrão do tema", "Adjustments back to the theme"), true).on_hover_text(t.tx("Anel, barra, dock, widgets e os conjuntos que você montou. A cor e o papel de parede ficam.", "Ring, bar, dock, widgets and the sets you made. The colour and the wallpaper stay.")).clicked() {
            *before = Some(std::mem::take(&mut c.custom));
        }
    } else if let Some(b) = before.clone() {
        ui.add_space(8.0);
        if ui::act(ui, "RotateCcw", t.tx("Desfazer: trazer meus ajustes de volta", "Undo: bring my adjustments back"), true).clicked() {
            (c.custom, *before) = (b, None);
        }
    }
}
fn colours(ui: &mut Ui, t: &I18n, c: &mut Config) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
        for (id, [r, g, b], pt, en) in COLOURS {
            let (name, on) = (t.tx(pt, en), c.tone == id);
            let (at, resp) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
            resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, name));
            ui.painter().circle_filled(at.center(), 12.0, Color32::from_rgb(r, g, b));
            if on || resp.hovered() || resp.has_focus() {
                ui.painter().circle_stroke(at.center(), 15.0, Stroke::new(1.5, if on { P.strong } else { P.muted }));
            }
            if resp.on_hover_text(name).clicked() {
                c.tone = id.into();
            }
        }
        ui.add_space(6.0);
        let own = !COLOURS.iter().any(|x| x.0 == c.tone);
        let l = ui.label(RichText::new(t.tx("Outra cor", "Another colour")).size(12.5).color(if own { P.strong } else { P.muted }));
        let now = COLOURS.iter().find(|x| x.0 == c.tone).map(|x| x.1).or_else(|| desk_model::colour::Colour::parse(&c.tone).map(|c| c.srgb())).unwrap_or(COLOURS[0].1);
        let mut v = now;
        if ui.color_edit_button_srgb(&mut v).labelled_by(l.id).changed() && v != now {
            c.tone = format!("#{:02x}{:02x}{:02x}", v[0], v[1], v[2]);
        }
    });
}

/// What is on the bar and on the dock, and how they are.
pub fn bars(ui: &mut Ui, t: &I18n, c: &mut Config) {
    let all = c.custom.surfaces(c.bars, &ECLIPSE.surfaces);
    let shown = |k: Kind| all.iter().find(|s| s.kind == k).map(|s| fill(s).1);
    // only what there is on these bars: a button that changes nothing looks broken
    let whole = Custom { hide: vec![], ..c.custom.clone() }.surfaces(c.bars, &ECLIPSE.surfaces);
    let here: Vec<&str> = custom::HIDES.into_iter().filter(|h| whole.iter().any(|s| [&s.start, &s.center, &s.end, &s.items].iter().any(|l| l.iter().any(|i| i.what == *h)))).collect();
    let bar = shown(Kind::Bar);
    let dock = shown(Kind::Dock);
    if let Some(a) = bar {
        ui.add_space(8.0);
        ui::card(ui, |ui| {
            let u = &mut c.custom;
            if let Some(v) = slide(ui, "Expand", t.tx("Altura da barra", "Height of the bar"), "", u.bar_size, custom::BAR) {
                u.bar_size = v;
            }
            if let Some(v) = slide(ui, "Eye", t.tx("Fundo da barra", "Background of the bar"), t.tx("Em zero só ficam os ícones e as letras.", "At zero only the icons and the letters stay."), a, 0.0..=1.0) {
                u.bar_fill = Some(v);
            }
            if c.bars == Layout::Single {
                flag(ui, "ChevronUp", t.tx("Barra em cima", "Bar at the top"), "", &mut u.bar_top);
                flag(ui, "LayoutGrid", t.tx("Programas no meio", "Programs in the middle"), "", &mut u.bar_center);
            }
            flag(ui, "Monitor", t.tx("Barra só no monitor principal", "Bar only on the main monitor"), "", &mut u.bar_main);
        });
    }
    if let Some(a) = dock {
        ui.add_space(8.0);
        ui::card(ui, |ui| {
            desk_option(ui, t, c, Of::Dock, "edge", "Move", t.tx("A borda do monitor onde ela fica.", "The edge of the monitor where it is."));
            let u = &mut c.custom;
            if let Some(v) = slide(ui, "Expand", t.tx("Tamanho da dock", "Size of the dock"), "", u.dock_size, custom::DOCK) {
                u.dock_size = v;
            }
            let grow = all.iter().find(|s| s.kind == Kind::Dock).map_or(1.0, |s| s.magnify.to);
            if let Some(v) = slide(ui, "Search", t.tx("Crescer com o mouse", "Grow under the mouse"), t.tx("Em 100% os ícones não crescem.", "At 100% the icons do not grow."), grow, custom::GROW) {
                u.dock_grow = Some(v);
            }
            if let Some(v) = slide(ui, "Eye", t.tx("Fundo da dock", "Background of the dock"), "", a, 0.0..=1.0) {
                u.dock_fill = Some(v);
            }
            flag(ui, "Monitor", t.tx("Dock em todos os monitores", "Dock on every monitor"), "", &mut u.dock_all);
        });
    }
    if c.start {
        ui.add_space(8.0);
        ui::card(ui, |ui| {
            desk_option(ui, t, c, Of::Start, "columns", "LayoutGrid", t.tx("No menu Iniciar do DarkHub.", "In the Start menu of DarkHub."));
            desk_option(ui, t, c, Of::Start, "lines", "LayoutGrid", t.tx("De programas, no menu Iniciar do DarkHub.", "Of programs, in the Start menu of DarkHub."));
        });
    }
    ui.add_space(8.0);
    ui::card(ui, |ui| {
        ui::lines(ui, t.tx("O que aparece", "What is shown"), t.tx("Clique para tirar ou pôr de volta. O botão do menu e os programas ficam sempre.", "Click to take away or to put back. The button of the menu and the programs always stay."));
        ui.add_space(6.0);
        let u = &mut c.custom;
        let u_sections = !u.sections.is_empty();
        ui.horizontal_wrapped(|ui| {
            for id in here {
                let name = match id {
                    "mark" => t.tx("Marca", "Mark"),
                    "active-app" => t.tx("Programa em uso", "Program in use"),
                    "profiles" if u_sections => t.tx("Conjuntos de widgets", "Sets of widgets"),
                    "profiles" => t.tx("Código, Jogo e Foco", "Code, Play and Focus"),
                    "tray" => t.tx("Ícones ocultos", "Hidden icons"),
                    "media-mini" => t.tx("Música", "Music"),
                    "network" => t.tx("Rede", "Network"),
                    "volume" => t.tx("Volume", "Volume"),
                    "battery" => t.tx("Bateria", "Battery"),
                    "clock" => t.tx("Data e hora", "Date and time"),
                    "notifications" => t.tx("Notificações", "Notifications"),
                    _ => t.tx("Lixeira", "Recycle Bin"),
                };
                let at = u.hide.iter().position(|h| h == id);
                if ui::pick(ui, at.is_none(), name).clicked() {
                    match at {
                        Some(n) => _ = u.hide.remove(n),
                        None => u.hide.push(id.into()),
                    }
                }
            }
        });
    });
}
/// A choice of `options::of_desk` that has no control of its own here.
fn desk_option(ui: &mut Ui, t: &I18n, c: &mut Config, of: Of, key: &str, icon: &'static str, help: &str) {
    let Some(o) = options::of_desk(of, c).iter().find(|o| o.key == key) else { return };
    let now = options::read(of, key, c, &ECLIPSE.surfaces);
    let mut v = now.clone();
    let name = t.tx(o.pt, o.en);
    gap(ui);
    ui::setting(ui, icon, name, help, |ui| match o.ask {
        Ask::Flag { .. } => {
            let mut on = v == true;
            if ui::switch(ui, &mut on, name).changed() {
                v = on.into();
            }
        }
        Ask::Pick(l) => {
            // added from the right
            for (value, pt, en) in l.iter().rev() {
                if ui::pick(ui, v == *value, t.tx(pt, en)).clicked() {
                    v = (*value).into();
                }
            }
        }
        Ask::Count { from, to, sign, .. } => {
            let mut n = v.as_u64().unwrap_or(0) as u32;
            ui.add_sized(vec2(28.0, 18.0), Label::new(RichText::new(format!("{n}{sign}")).font(theme::mono(12.5)).color(P.text)));
            ui.spacing_mut().slider_width = 150.0;
            let s = ui.add(egui::Slider::new(&mut n, from..=to).show_value(false));
            s.widget_info(|| WidgetInfo::labeled(Role::Slider, true, name));
            if s.changed() {
                v = n.into();
            }
        }
    });
    if v != now {
        options::write(of, key, c, &v);
    }
}

/// What the block of the sets keeps while the page is open.
#[derive(Default)]
pub struct Sets {
    /// A name is being typed: it goes to the desktop when the field is left.
    pub typing: bool,
    /// The set that is about to be deleted.
    removing: Option<String>,
}

/// The size of the widgets, and which there are in each set.
/// `out`: the set that is on the desktop, and the ones of it that have no place there.
pub fn widgets(ui: &mut Ui, t: &I18n, c: &mut Config, profile: &mut String, out: &(String, Vec<String>), sets: &mut Sets) {
    // the names and the widgets of the theme are only known of the one that ships
    let bare = (c.theme == ECLIPSE.id).then(|| &*ECLIPSE);
    let u = &mut c.custom;
    ui::card(ui, |ui| {
        if let Some(v) = slide(ui, "Expand", t.tx("Tamanho dos widgets", "Size of the widgets"), "", u.widget_size, custom::WIDGET) {
            u.widget_size = v;
        }
        if let Some(v) = slide(ui, "Eye", t.tx("Fundo dos widgets", "Background of the widgets"), "", u.widget_fill.unwrap_or(0.82), 0.0..=1.0) {
            u.widget_fill = Some(v);
        }
        if !u.sections.is_empty() {
            // the sides chosen before say nothing any more: everything is in the sets
            return of_sets(ui, t, &mut u.sections, bare, profile, out, sets);
        }
        // none yet, or one of the person that is not there any more
        if !ECLIPSE.profiles.iter().any(|p| p.id == *profile) {
            *profile = "code".into();
        }
        gap(ui);
        ui::setting(ui, "Layers", t.tx("Widgets de cada conjunto", "Widgets of each set"), t.tx("Escolha o conjunto e onde fica cada widget dele.", "Choose the set and where each of its widgets is."), |ui| {
            // the names are the ones of the theme: with another one nothing would reach the desktop
            for p in ECLIPSE.profiles.iter().rev() {
                let name = match p.id.as_str() {
                    "code" => t.tx("Código", "Code"),
                    "play" => t.tx("Jogo", "Play"),
                    "calm" => t.tx("Foco", "Focus"),
                    _ => Theme::said(&p.name, t.tx("pt-BR", "en-US")),
                };
                ui::choice(ui, profile, p.id.clone(), name);
            }
        });
        // the hour is chosen with the ring
        for id in WIDGETS.into_iter().filter(|w| *w != "clock") {
            ui.add_space(8.0);
            let (icon, name) = match id {
                "repos" => ("Route", t.tx("Repositórios", "Repositories")),
                "ports" => ("Plug", t.tx("Portas em uso", "Ports in use")),
                "machine" => ("Cpu", t.tx("Este PC", "This PC")),
                "clips-text" => ("Clipboard", t.tx("Copiados", "Copied")),
                "library" => ("Gamepad2", t.tx("Continuar jogando", "Keep playing")),
                "last-session" => ("Trophy", t.tx("Última sessão", "Last session")),
                "gpu" => ("Gpu", t.tx("Placa de vídeo", "Graphics card")),
                _ => ("Music", t.tx("Música", "Music")),
            };
            let was = u.side(&ECLIPSE, profile, id);
            let mut side = was.clone();
            let away = !was.is_empty() && out.0 == *profile && out.1.iter().any(|w| w == id);
            let line = if away { t.tx("Não coube no monitor principal. Diminua o tamanho dos widgets, troque o lado dele ou deixe de mostrar outro.", "It did not fit on the main monitor. Make the widgets smaller, change its side or stop showing another one.") } else { "" };
            ui::setting(ui, icon, name, line, |ui| {
                ui.push_id(id, |ui| {
                    ui::choice(ui, &mut side, String::new(), t.tx("Não mostrar", "Not shown"));
                    if id == "player" {
                        ui::choice(ui, &mut side, "bottom".into(), t.tx("Embaixo", "At the bottom"));
                    } else {
                        ui::choice(ui, &mut side, "right".into(), t.tx("Direita", "Right"));
                        ui::choice(ui, &mut side, "left".into(), t.tx("Esquerda", "Left"));
                    }
                });
            });
            if side != was {
                u.put(&ECLIPSE, profile, id, &side);
            }
        }
    });
}

/// The name of a set as the bar says it.
fn called(s: &Section, bare: Option<&Theme>, t: &I18n) -> String {
    if !s.name.trim().is_empty() {
        return s.name.clone();
    }
    match (bare, s.id.as_str()) {
        (Some(_), "code") => t.tx("Código", "Code").into(),
        (Some(_), "play") => t.tx("Jogo", "Play").into(),
        (Some(_), "calm") => t.tx("Foco", "Focus").into(),
        _ => Theme::said(&s.profile(bare.unwrap_or(&Theme::default())).name, t.tx("pt-BR", "en-US")).into(),
    }
}
/// A widget of a kind as it comes to a set: with what the theme says of it, in the column it has there.
fn fresh_widget(s: &Section, bare: Option<&Theme>, kind: &str) -> Widget {
    let all = bare.map_or(&[][..], |t| &t.profiles);
    let theirs = all.iter().filter(|p| p.id == s.id).chain(all).flat_map(|p| &p.widgets).find(|w| w.name() == kind);
    let mut w = theirs.cloned().unwrap_or_else(|| Widget::plain(kind));
    let side = w.at.split(' ').next().unwrap_or_default();
    w.at = if kind == "player" { "bottom" } else if side == "right" { "right" } else { "left" }.into();
    (w.place, w.id) = (None, sections::fresh(kind, |x| s.widgets.iter().any(|w| w.id == x)));
    w
}
/// `18`, `18:30` or `18h30`.
fn clock(s: &str) -> Option<u16> {
    let (h, m) = s.trim().split_once([':', 'h']).unwrap_or((s.trim(), ""));
    let h: u16 = h.trim().parse().ok()?;
    let m: u16 = if m.trim().is_empty() { 0 } else { m.trim().parse().ok()? };
    (h < 24 && m < 60).then(|| h * 60 + m)
}
fn hour(ui: &mut Ui, name: &str, m: &mut u16) {
    let l = ui.label(RichText::new(name).size(12.5).color(P.muted));
    ui.add(egui::DragValue::new(m).range(0..=1439).speed(5.0).update_while_editing(false).custom_formatter(|v, _| format!("{:02}:{:02}", v as u32 / 60, v as u32 % 60)).custom_parser(|s| clock(s).map(f64::from))).labelled_by(l.id);
}
/// The sets of the person: which there are, what is in each and what brings it.
fn of_sets(ui: &mut Ui, t: &I18n, l: &mut Vec<Section>, bare: Option<&Theme>, profile: &mut String, out: &(String, Vec<String>), sets: &mut Sets) {
    if !l.iter().any(|s| s.id == *profile) {
        *profile = l.first().map_or_else(String::new, |s| s.id.clone());
    }
    let full = l.len() >= sections::MOST;
    gap(ui);
    ui::setting(ui, "Layers", t.tx("Seus conjuntos de widgets", "Your sets of widgets"), t.tx("A barra troca entre eles. Escolha um para ver e mudar.", "The bar changes between them. Choose one to see and change it."), |_| {});
    ui.add_space(6.0);
    let mut new = None;
    ui.horizontal_wrapped(|ui| {
        for s in l.iter() {
            ui::choice(ui, profile, s.id.clone(), called(s, bare, t));
        }
        if ui::act(ui, "Plus", t.tx("Novo conjunto", "New set"), !full).on_disabled_hover_text(t.tx("Já são 12, o máximo.", "There are 12 already, the most.")).clicked() {
            new = Some(None);
        }
    });
    let Some(n) = l.iter().position(|s| s.id == *profile) else { return };
    let name = called(&l[n], bare, t);
    let icon = sections::ICONS.into_iter().find(|i| *i == l[n].icon).unwrap_or("Star");
    let more = l.len() > 1;
    let mut remove = false;
    ui.add_space(8.0);
    ui::setting(ui, icon, t.tx("Nome do conjunto", "Name of the set"), "", |ui| {
        // added from the right
        if ui::risk(ui, "Trash2", t.tx("Apagar", "Delete"), more).on_disabled_hover_text(t.tx("O último conjunto fica.", "The last set stays.")).clicked() {
            remove = true;
        }
        if ui::act(ui, "Copy", t.tx("Duplicar", "Duplicate"), !full).on_disabled_hover_text(t.tx("Já são 12, o máximo.", "There are 12 already, the most.")).clicked() {
            new = Some(Some(l[n].id.clone()));
        }
        let label = t.tx("Nome do conjunto", "Name of the set");
        let r = ui.add(egui::TextEdit::singleline(&mut l[n].name).char_limit(24).hint_text(name.as_str()).desired_width(180.0));
        r.ctx.accesskit_node_builder(r.id, |node| node.set_label(label));
        sets.typing |= r.has_focus();
        if r.lost_focus() {
            l[n].name = sections::cut(&l[n].name);
        }
    });
    if remove {
        sets.removing = Some(l[n].id.clone());
    }
    let s = &mut l[n];
    ui.add_space(8.0);
    let line = if s.when.is_empty() { t.tx("Só quando você escolhe.", "Only when you choose it.") } else { t.tx("Quando qualquer uma destas vale. Programa passa na frente de monitor, e monitor na frente de horário.", "When any of these holds. A program goes before a monitor, and a monitor before the hour.") };
    ui::setting(ui, "Clock", t.tx("Quando entra sozinho", "When it comes by itself"), line, |_| {});
    let mut gone = None;
    for (k, when) in s.when.iter_mut().enumerate() {
        ui.push_id(("when", k), |ui| {
            ui.horizontal_wrapped(|ui| {
                match when {
                    When::Hours { from, to } => {
                        hour(ui, t.tx("Das", "From"), from);
                        hour(ui, t.tx("às", "to"), to);
                    }
                    When::Program { exe } => {
                        let label = t.tx("Com este programa aberto", "With this program open");
                        let words = ui.label(RichText::new(label).size(12.5).color(P.muted));
                        let r = ui.add(egui::TextEdit::singleline(exe).char_limit(64).hint_text("code.exe").desired_width(180.0)).labelled_by(words.id);
                        sets.typing |= r.has_focus();
                        if r.lost_focus() {
                            // the file of the program, without its folder
                            *exe = exe.rsplit(['\\', '/']).next().unwrap_or_default().trim().to_string();
                        }
                    }
                    When::Monitor { id } => {
                        let words = if id.is_empty() { t.tx("Com um segundo monitor ligado", "With a second monitor on") } else { t.tx("Com o monitor escolhido na área de trabalho ligado", "With the monitor chosen on the desktop on") };
                        ui.label(RichText::new(words).size(12.5).color(P.muted));
                    }
                }
                if ui::small(ui, t.tx("Tirar", "Remove")).clicked() {
                    gone = Some(k);
                }
            });
        });
    }
    if let Some(k) = gone {
        s.when.remove(k);
    }
    if s.when.len() < 6 {
        ui.horizontal_wrapped(|ui| {
            if ui::small(ui, t.tx("Adicionar horário", "Add hours")).clicked() {
                s.when.push(When::Hours { from: 18 * 60, to: 23 * 60 });
            }
            if ui::small(ui, t.tx("Adicionar programa", "Add a program")).clicked() {
                s.when.push(When::Program { exe: String::new() });
            }
        });
    }
    let room = s.widgets.len() < sections::WIDGETS_MOST;
    for id in WIDGETS {
        ui.add_space(8.0);
        let (icon, pt, en) = options::title(id);
        let many = s.widgets.iter().filter(|w| w.name() == id).count();
        let away = many > 0 && out.0 == s.id && out.1.iter().any(|w| w == id);
        let line = if away {
            t.tx("Não coube no monitor principal. Diminua o tamanho dos widgets ou tire outro.", "It did not fit on the main monitor. Make the widgets smaller or take another one out.").to_string()
        } else if many > 1 {
            t.tx("{n} deste tipo. Desligar tira todos.", "{n} of this kind. Turning it off takes all of them out.").replace("{n}", &many.to_string())
        } else if many == 0 && !room {
            t.tx("O conjunto está cheio.", "The set is full.").to_string()
        } else {
            String::new()
        };
        let name = t.tx(pt, en);
        let mut on = many > 0;
        let mut changed = false;
        ui::setting(ui, icon, name, &line, |ui| {
            ui.add_enabled_ui(on || room, |ui| changed = ui::switch(ui, &mut on, name).changed());
        });
        if changed && on {
            let w = fresh_widget(s, bare, id);
            s.widgets.push(w);
        } else if changed {
            s.widgets.retain(|w| w.name() != id);
        }
    }
    if let Some(like) = new {
        let name = match &like {
            Some(_) => format!("{name} 2"),
            None => t.tx("Novo conjunto", "New set").into(),
        };
        if let Some(id) = sections::add(l, &name, like.as_deref()) {
            *profile = id;
        }
    }
    if let Some(id) = sets.removing.clone() {
        let text = t.tx("O conjunto {n} e os widgets dele saem da área de trabalho.", "The set {n} and its widgets leave the desktop.").replace("{n}", &l.iter().find(|s| s.id == id).map_or_else(String::new, |s| called(s, bare, t)));
        if let Some(yes) = ui::confirm(ui.ctx(), t, "desk-set", t.tx("Apagar este conjunto?", "Delete this set?"), &text, t.tx("Apagar conjunto", "Delete the set")) {
            sets.removing = None;
            if yes {
                sections::remove(l, &id);
            }
        }
    }
}

/// What the block of the widget of games keeps while the page is open.
#[derive(Default)]
pub struct Shelf {
    find: String,
    /// The library being read for the first time.
    read: Job<bool>,
    failed: bool,
    /// The person asked to go to the library.
    pub open_library: bool,
}
/// The games that the desktop can show, the last played first, as it reads them.
fn listed(l: &[Game]) -> Vec<&Game> {
    let steam = |g: &Game| g.store == "Steam" && !g.store_id.is_empty() && g.store_id.bytes().all(|b| b.is_ascii_digit());
    let mut l: Vec<&Game> = l.iter().filter(|g| !g.hidden && !g.shop.gone && (!g.exe_path.is_empty() || steam(g))).collect();
    l.sort_by_key(|g| std::cmp::Reverse(g.last().max(0)));
    l
}
/// The order of the block: the pinned ones first, as they are on the widget, then the others.
fn ordered<'a>(c: &Games, all: &[&'a Game]) -> Vec<&'a Game> {
    let mut l: Vec<&'a Game> = vec![];
    for p in c.pinned.iter().filter(|p| !c.hidden.contains(p)) {
        if !l.iter().any(|g| g.id == *p) {
            l.extend(all.iter().find(|g| g.id == *p).copied());
        }
    }
    let rest: Vec<&'a Game> = all.iter().filter(|g| !l.iter().any(|x| x.id == g.id)).copied().collect();
    l.extend(rest);
    l
}
/// Pins it, last of the pinned, or lets it go. A pinned one is not hidden.
fn pin(c: &mut Games, id: &str) {
    if c.pinned.iter().any(|p| p == id) && !c.hidden.iter().any(|h| h == id) {
        c.pinned.retain(|p| p != id);
    } else {
        c.hidden.retain(|h| h != id);
        c.pinned.retain(|p| p != id);
        c.pinned.push(id.into());
    }
}
/// Hides it, or shows it again. A hidden one is not pinned.
fn hide(c: &mut Games, id: &str) {
    if c.hidden.iter().any(|h| h == id) {
        c.hidden.retain(|h| h != id);
    } else {
        c.pinned.retain(|p| p != id);
        c.hidden.push(id.into());
    }
}
/// One place up or down among the pinned ones that are seen: an id that is not in the library now keeps its own.
fn shift(c: &mut Games, id: &str, up: bool, here: impl Fn(&str) -> bool) {
    let Some(at) = c.pinned.iter().position(|p| p == id) else { return };
    let seen = |p: &String| here(p) && !c.hidden.contains(p);
    let with = if up { c.pinned[..at].iter().rposition(seen) } else { c.pinned[at + 1..].iter().position(seen).map(|n| at + 1 + n) };
    if let Some(with) = with {
        c.pinned.swap(at, with);
    }
}
#[derive(Clone, Copy)]
enum Move {
    Pin,
    Hide,
    Up,
    Down,
}

/// Which games the widget of games has, how many and how large. Only while some set has the widget.
pub fn games(ui: &mut Ui, t: &I18n, c: &mut Config, shelf: &mut Shelf) {
    let u = &mut c.custom;
    let there = if u.sections.is_empty() { ECLIPSE.profiles.iter().any(|p| !u.side(&ECLIPSE, &p.id, "library").is_empty()) } else { u.sections.iter().any(|s| s.widgets.iter().any(|w| w.name() == "library")) };
    if !there {
        return;
    }
    // chosen for one of them on the desktop itself
    let own = u.sections.iter().flat_map(|s| &s.widgets).any(|w| w.name() == "library" && ["size", "count", "only"].iter().any(|k| w.props.contains_key(*k)));
    let of_theme = ECLIPSE.profiles.iter().flat_map(|p| &p.widgets).find(|w| w.name() == "library").map_or(4, |w| w.number("show", 4));
    let g = &mut u.games;
    ui.add_space(16.0);
    ui::section(ui, t.tx("Jogos do widget", "Games of the widget"));
    ui.add_space(4.0);
    if own {
        ui::notice(ui, P.muted, t.tx("Algum widget de jogos tem uma escolha própria, feita na área de trabalho. O que você mudar aqui passa a valer para todos.", "Some widget of games has a choice of its own, made on the desktop. What you change here counts for all of them."));
        ui.add_space(4.0);
    }
    let was = (g.size, g.count, g.only);
    ui::card(ui, |ui| {
        ui::setting(ui, "Expand", t.tx("Tamanho das capas", "Size of the covers"), t.tx("Nas grandes aparece o nome de cada jogo.", "The large ones show the name of each game."), |ui| {
            // added from the right
            for (v, s) in [(Size::Large, t.tx("Grandes", "Large")), (Size::Medium, t.tx("Médias", "Medium")), (Size::Small, t.tx("Pequenas", "Small"))] {
                ui::choice(ui, &mut g.size, v, s);
            }
        });
        gap(ui);
        let name = t.tx("Quantos jogos", "How many games");
        ui::setting(ui, "Hash", name, t.tx("Se não couberem na tela, ficam os primeiros.", "When they do not fit on the screen, the first ones stay."), |ui| {
            if ui::pick(ui, g.count.is_none(), t.tx("Do tema ({n})", "Of the theme ({n})").replace("{n}", &of_theme.to_string())).clicked() {
                g.count = None;
            }
            let mut n = g.many(of_theme);
            ui.add_sized(vec2(28.0, 18.0), Label::new(RichText::new(n.to_string()).font(theme::mono(12.5)).color(P.text)));
            ui.spacing_mut().slider_width = 150.0;
            let s = ui.add(egui::Slider::new(&mut n, COUNT).show_value(false));
            s.widget_info(|| WidgetInfo::labeled(Role::Slider, true, name));
            if s.changed() {
                g.count = Some(n);
            }
        });
        flag(ui, "Pin", t.tx("Só os que eu fixar", "Only the ones I pin"), t.tx("Desligado, os últimos jogados completam os lugares.", "Off, the last played fill the places that are left."), &mut g.only);
    });
    if (g.size, g.count, g.only) != was {
        u.games_alike();
    }
    let g = &mut u.games;
    ui.add_space(8.0);
    if let Some(r) = shelf.read.poll() {
        shelf.failed = r != Ok(true);
    }
    // only what is already in memory is looked at here: the file is read on a thread
    let Some(library) = dh_games::library_now() else {
        if !shelf.failed && !shelf.read.running() {
            shelf.read.start(ui.ctx(), || dh_games::read_library().is_ok());
        }
        let error = shelf.failed.then(|| t.tx("A biblioteca de jogos não pôde ser lida.", "The game library could not be read."));
        if ui::waiting(ui, t, error, 3, 48.0) {
            shelf.failed = false;
        }
        return;
    };
    let all = listed(&library.games);
    if all.is_empty() {
        ui::empty(ui, "Gamepad2", t.tx("Nenhum jogo na biblioteca", "No game in the library"), t.tx("Abra a biblioteca para o DarkHub procurar os jogos deste PC.", "Open the library so DarkHub looks for the games of this PC."), |ui| {
            if ui::act(ui, "LibraryBig", t.tx("Abrir a biblioteca de jogos", "Open the game library"), true).clicked() {
                shelf.open_library = true;
            }
        });
        return;
    }
    ui::card(ui, |ui| {
        ui::lines(ui, t.tx("Escolha e ordene", "Choose and order"), t.tx("Os fixados vêm primeiro, nesta ordem. Os escondidos nunca aparecem no widget.", "The pinned ones come first, in this order. The hidden ones are never on the widget."));
        if g.only && !all.iter().any(|x| g.pinned.contains(&x.id) && !g.hidden.contains(&x.id)) {
            ui.add_space(4.0);
            ui::notice(ui, P.warn, t.tx("Nenhum jogo fixado: o widget fica vazio até você fixar um.", "No game is pinned: the widget stays empty until you pin one."));
        }
        if all.len() > 8 {
            ui.add_space(6.0);
            ui::search(ui, &mut shelf.find, t.tx("Buscar jogo", "Look for a game"), 260.0);
        }
        ui.add_space(6.0);
        let find = if all.len() > 8 { shelf.find.trim().to_lowercase() } else { String::new() };
        let on: Vec<&str> = g.pick(&all, |x| x.id.as_str(), of_theme).into_iter().map(|x| x.id.as_str()).collect();
        let mut list = ordered(g, &all);
        let pinned: Vec<&str> = list.iter().filter(|x| g.pinned.contains(&x.id) && !g.hidden.contains(&x.id)).map(|x| x.id.as_str()).collect();
        list.retain(|x| x.name.to_lowercase().contains(&find));
        if list.is_empty() {
            ui::help(ui, t.tx("Nenhum jogo com esse nome.", "No game with that name."));
        }
        let mut act: Option<(Move, &str)> = None;
        egui::ScrollArea::vertical().id_salt("widget-games").max_height(368.0).min_scrolled_height(368.0).auto_shrink([false, true]).show(ui, |ui| {
            for game in list {
                let id = game.id.as_str();
                let hidden = g.hidden.contains(&game.id);
                let place = pinned.iter().position(|p| *p == id);
                let line = if hidden {
                    t.tx("Escondido", "Hidden")
                } else if place.is_some() && !on.contains(&id) {
                    t.tx("Fixado, mas sem lugar: aumente a quantidade", "Pinned, but with no place: show more games")
                } else if place.is_some() {
                    t.tx("Fixado", "Pinned")
                } else if on.contains(&id) {
                    t.tx("No widget", "On the widget")
                } else {
                    ""
                };
                let row = ui::row(ui, id, &game.name, place.is_some(), 48.0, |ui| {
                    ui::at_right(ui, |ui| {
                        let mut button = |ui: &mut Ui, icon: &'static str, what: &str, does: Move| {
                            if ui::icon_button(ui, icon, &what.replace("{n}", &game.name)).clicked() {
                                act = Some((does, id));
                            }
                        };
                        if hidden {
                            button(ui, "Eye", t.tx("Mostrar {n}", "Show {n}"), Move::Hide);
                        } else {
                            button(ui, "EyeOff", t.tx("Esconder {n}", "Hide {n}"), Move::Hide);
                        }
                        match place {
                            Some(n) => {
                                button(ui, "XCircle", t.tx("Desafixar {n}", "Unpin {n}"), Move::Pin);
                                if n + 1 < pinned.len() {
                                    button(ui, "ChevronDown", t.tx("Descer {n}", "Move {n} down"), Move::Down);
                                }
                                if n > 0 {
                                    button(ui, "ChevronUp", t.tx("Subir {n}", "Move {n} up"), Move::Up);
                                }
                            }
                            None => button(ui, "Pin", t.tx("Fixar {n}", "Pin {n}"), Move::Pin),
                        }
                    });
                    let (r, _) = ui.allocate_exact_size(vec2(28.0, 40.0), Sense::hover());
                    dh_games::cover(ui, r, game, 4.0);
                    ui.add_space(4.0);
                    ui::lines(ui, &game.name, line);
                });
                if row.clicked() && !hidden {
                    act = Some((Move::Pin, id));
                }
            }
        });
        match act {
            Some((Move::Pin, id)) => pin(g, id),
            Some((Move::Hide, id)) => hide(g, id),
            Some((does, id)) => shift(g, id, matches!(does, Move::Up), |p| all.iter().any(|x| x.id == p)),
            None => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn game(id: &str, last: i64) -> Game {
        Game { id: id.into(), name: id.to_uppercase(), exe_path: "C:/g.exe".into(), last_played_at: last, ..Default::default() }
    }
    fn ids(l: &[&Game]) -> Vec<String> {
        l.iter().map(|g| g.id.clone()).collect()
    }
    /// A desktop with everything where it can go wrong: a dock at a side, widgets placed past the edges, large ones, many of a kind.
    fn crowded(edge: Edge) -> Config {
        use desk_model::place::{Anchor, Place};
        let mut c = Config { video: Some("a.mp4".into()), ..Default::default() };
        c.custom.dock_side = Some(edge);
        let s = &mut c.custom.own(&ECLIPSE)[0];
        s.widgets.clear();
        for (n, (anchor, x, y)) in [(Anchor::TopLeft, -9000, -9000), (Anchor::BottomRight, 9000, 9000), (Anchor::Center, 0, 0), (Anchor::Top, 0, 40000)].into_iter().enumerate() {
            let id = s.put(["gpu", "gpu", "library", "clock"][n], Place { anchor, x, y, ..Default::default() }).unwrap();
            let w = s.widget(&id).unwrap();
            (w.scale, w.size) = (2.0, [900.0, 0.0]);
        }
        for at in ["left", "right", "bottom"].into_iter().cycle().take(15) {
            let mut w = Widget::plain(if at == "bottom" { "player" } else { "ports" });
            w.at = at.into();
            s.widgets.push(w);
        }
        c
    }
    #[test]
    fn the_preview_draws_everything_inside() {
        let r = Rect::from_min_size(pos2(10.0, 20.0), vec2(320.0, 180.0));
        let area = Rect::from_min_max(pos2(30.0, 26.0), pos2(330.0, 176.0));
        let c = crowded(Edge::Left);
        let l = &c.custom.sections[0].widgets;
        let drawn = spots(&c, l, r, area, [150.0, 60.0, 190.0, 100.0]);
        assert!(drawn.len() >= 6 && drawn.iter().all(|x| area.expand(0.01).contains_rect(x.1)), "{:?}", drawn.iter().map(|x| x.1).collect::<Vec<_>>());
        // one that is on another monitor is not on this drawing
        let mut away = l[0].clone();
        away.place.as_mut().unwrap().monitor = "ab".into();
        assert!(spots(&c, std::slice::from_ref(&away), r, area, [0.0; 4]).is_empty());
        for edge in [Edge::Left, Edge::Right, Edge::Bottom] {
            let (ctx, c) = (egui::Context::default(), crowded(edge));
            let mut at = Rect::NOTHING;
            let mut frame = || ctx.run_ui(Default::default(), |ui| {
                at = ui.allocate_exact_size(vec2(320.0, 180.0), Sense::hover()).0;
                mini(ui, at, &c, &c.custom.sections[0].id, CornerRadius::same(8));
            });
            theme::install(&ctx);
            frame().textures_delta.clear(); // the fonts arrive in the second frame
            let mut out = frame();
            out.textures_delta.clear();
            let ours: Vec<_> = out.shapes.iter().filter(|s| at.expand(0.5).contains_rect(s.clip_rect)).map(|s| s.shape.visual_bounding_rect()).collect();
            assert!(ours.len() > 20 && ours.iter().all(|b| at.expand(2.0).contains_rect(*b)), "{edge:?} {:?}", ours.iter().filter(|b| !at.expand(2.0).contains_rect(**b)).collect::<Vec<_>>());
        }
    }
    #[test]
    fn hours_are_read_as_people_write_them() {
        assert_eq!(["7", "07:30", " 23h59 ", "18h"].map(clock), [Some(420), Some(450), Some(1439), Some(1080)]);
        assert_eq!(["", "24:00", "1:60", "x", "-1"].map(clock), [None; 5]);
    }
    #[test]
    fn the_block_lists_what_the_desktop_can_show() {
        let mut l = vec![game("a", 1), game("b", 3), game("c", 2), game("d", 9), game("e", 8), game("f", 0)];
        l[3].hidden = true;
        l[4].shop.gone = true;
        l[5].exe_path.clear();
        assert_eq!(ids(&listed(&l)), ["b", "c", "a"]);
        let mut c = Games::default();
        let all = listed(&l);
        pin(&mut c, "a");
        pin(&mut c, "c");
        assert_eq!(ids(&ordered(&c, &all)), ["a", "c", "b"]);
    }
    #[test]
    fn pinning_ordering_and_hiding() {
        let mut c = Games::default();
        for id in ["a", "gone", "b", "c"] {
            pin(&mut c, id);
        }
        let here = |p: &str| p != "gone";
        // the one that is not in the library is passed over, and stays for when it comes back
        shift(&mut c, "b", true, here);
        assert_eq!(c.pinned, ["b", "gone", "a", "c"]);
        shift(&mut c, "b", false, here);
        assert_eq!(c.pinned, ["a", "gone", "b", "c"]);
        shift(&mut c, "a", true, here);
        shift(&mut c, "c", false, here);
        shift(&mut c, "nobody", true, here);
        assert_eq!(c.pinned, ["a", "gone", "b", "c"]);
        hide(&mut c, "b");
        assert_eq!((c.pinned.as_slice(), c.hidden.as_slice()), (["a", "gone", "c"].map(String::from).as_slice(), ["b".to_string()].as_slice()));
        pin(&mut c, "b");
        assert!(c.hidden.is_empty() && c.pinned.last().is_some_and(|p| p == "b"));
        pin(&mut c, "b");
        hide(&mut c, "a");
        hide(&mut c, "a");
        assert_eq!((c.pinned.as_slice(), c.hidden.len()), (["gone", "c"].map(String::from).as_slice(), 0));
    }
}
