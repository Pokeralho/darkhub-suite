//! What the person changes over the theme, and a small desktop that shows it before it is on the real one.
use desk_model::custom::{self, Clock, Custom, SETS, Set};
use desk_model::files::{Config, Pace};
use desk_model::shell::{Edge, Item, Kind, Layout, Surface, WIDGETS};
use desk_model::theme::Theme;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui;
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
    // on a small drawing a true bar would be a line
    let size = |v: f32| (v * k).max(v * 0.17);
    for s in c.custom.surfaces(c.bars, &t.surfaces) {
        let (name, a) = fill(&s);
        let back = ink(name).gamma_multiply(a);
        let icon = size(s.icon);
        if s.kind == Kind::Dock {
            let n = s.items.iter().map(|i| if i.what == "pinned" { 5 } else { usize::from(i.what != "separator" && i.what != "running") }).sum::<usize>();
            let (step, pad) = (icon * 1.2, icon * 0.24);
            let wide = step * n as f32 + pad;
            let b = Rect::from_min_size(pos2(r.center().x - wide / 2.0, bottom - size(s.float) - icon - pad * 2.0), vec2(wide, icon + pad * 2.0));
            p.rect(b, icon * 0.42, back, Stroke::new(1.0, ink("line")), StrokeKind::Inside);
            for i in 0..n {
                // one of them as it is under the mouse
                let g = if i == 3 { 1.0 + (s.magnify.to - 1.0) * 0.8 } else { 1.0 };
                let (x, foot) = (b.left() + pad + step * (i as f32 + 0.5) - icon * 0.1, b.bottom() - pad);
                p.rect_filled(Rect::from_min_max(pos2(x - icon * g / 2.0, foot - icon * g), pos2(x + icon * g / 2.0, foot)), icon * 0.24, corona);
            }
            bottom = b.top();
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
    let Some(w) = t.profiles.iter().find(|p| p.id == profile).filter(|_| c.widgets) else { return };
    let u = c.custom.widget_size * k;
    let a = c.custom.widget_fill.unwrap_or(0.82);
    let mut down = [top + 34.0 * k; 2];
    for w in &w.widgets {
        let wide = if w.size[0] > 0.0 { w.size[0] } else { 320.0 } * u;
        let tall = if w.name() == "player" { 116.0 } else { 150.0 } * u;
        let b = match w.at.split(' ').next().unwrap_or_default() {
            "bottom" => Rect::from_min_size(pos2(r.center().x - wide / 2.0, bottom - tall - 24.0 * k), vec2(wide, tall)),
            side => {
                let i = usize::from(side == "right");
                let x = if i == 1 { r.right() - 28.0 * k - wide } else { r.left() + 28.0 * k };
                let y = custom::past([at.x - round, at.y - round, at.x + round, at.y + round], [x, down[i], x + wide, down[i] + tall]);
                down[i] = y + tall + 14.0 * k;
                Rect::from_min_size(pos2(x, y), vec2(wide, tall))
            }
        };
        p.rect(b, 14.0 * k, ink("panel").gamma_multiply(a), Stroke::new(1.0, ink("line")), StrokeKind::Inside);
        for (n, long) in [0.45, 0.8, 0.65].into_iter().enumerate() {
            p.rect_filled(Rect::from_min_size(b.min + vec2(16.0 * u, 20.0 * u + 38.0 * u * n as f32), vec2((wide - 32.0 * u) * long, (10.0 * u).max(1.0))), 1.0, if n == 0 { ink("text") } else { ink("line") });
        }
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
    ui::help(ui, t.tx("Um clique troca a barra e a dock. Cor, anel e widgets ficam como você deixou, e tudo pode ser ajustado depois.", "One click changes the bar and the dock. Colour, ring and widgets stay as you left them, and everything can be adjusted after."));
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
        if ui::act(ui, "RotateCcw", t.tx("Voltar os ajustes ao padrão do tema", "Adjustments back to the theme"), true).on_hover_text(t.tx("Anel, barra, dock e widgets. A cor e o papel de parede ficam.", "Ring, bar, dock and widgets. The colour and the wallpaper stay.")).clicked() {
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
    let u = &mut c.custom;
    if let Some(a) = shown(Kind::Bar) {
        ui.add_space(8.0);
        ui::card(ui, |ui| {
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
    if let Some(a) = shown(Kind::Dock) {
        ui.add_space(8.0);
        ui::card(ui, |ui| {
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
    ui.add_space(8.0);
    ui::card(ui, |ui| {
        ui::lines(ui, t.tx("O que aparece", "What is shown"), t.tx("Clique para tirar ou pôr de volta. O botão do menu e os programas ficam sempre.", "Click to take away or to put back. The button of the menu and the programs always stay."));
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            for id in here {
                let name = match id {
                    "mark" => t.tx("Marca", "Mark"),
                    "active-app" => t.tx("Programa em uso", "Program in use"),
                    "profiles" => t.tx("Código, Jogo e Foco", "Code, Play and Focus"),
                    "tray" => t.tx("Ícones ocultos", "Hidden icons"),
                    "media-mini" => t.tx("Música", "Music"),
                    "network" => t.tx("Rede", "Network"),
                    "volume" => t.tx("Volume", "Volume"),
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
/// The size of the widgets, and which there are in each profile.
/// `out`: the set that is on the desktop, and the ones of it that have no place there.
pub fn widgets(ui: &mut Ui, t: &I18n, c: &mut Config, profile: &mut String, out: &(String, Vec<String>)) {
    let u = &mut c.custom;
    ui::card(ui, |ui| {
        if let Some(v) = slide(ui, "Expand", t.tx("Tamanho dos widgets", "Size of the widgets"), "", u.widget_size, custom::WIDGET) {
            u.widget_size = v;
        }
        if let Some(v) = slide(ui, "Eye", t.tx("Fundo dos widgets", "Background of the widgets"), "", u.widget_fill.unwrap_or(0.82), 0.0..=1.0) {
            u.widget_fill = Some(v);
        }
        if profile.is_empty() {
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
