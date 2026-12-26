//! "Eclipse" design tokens (docs/DESIGN.md) as egui colours, fonts and style.
use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle};
use std::sync::{Arc, LazyLock};

/// OKLCH to sRGB, so the tokens are the same numbers as in `src/style.css`.
pub fn oklch(l: f32, c: f32, h: f32) -> Color32 {
    let (a, b) = (c * h.to_radians().cos(), c * h.to_radians().sin());
    let l_ = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m_ = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s_ = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    let g = |x: f32| {
        let x = x.clamp(0.0, 1.0);
        let v = if x <= 0.003_130_8 { 12.92 * x } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 };
        (v * 255.0).round() as u8
    };
    Color32::from_rgb(
        g(4.076_741_7 * l_ - 3.307_711_6 * m_ + 0.230_969_94 * s_),
        g(-1.268_438 * l_ + 2.609_757_4 * m_ - 0.341_319_4 * s_),
        g(-0.004_196_086_3 * l_ - 0.703_418_6 * m_ + 1.707_614_7 * s_),
    )
}

pub struct Palette {
    pub bg: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub raised: Color32,
    pub line: Color32,
    pub line_strong: Color32,
    pub faint: Color32,
    pub muted: Color32,
    pub soft: Color32,
    pub text: Color32,
    pub strong: Color32,
    pub corona: Color32,
    pub corona_hover: Color32,
    pub ink: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub bad: Color32,
    /// The eye that wakes up: only the iris of an icon under attention and the big eye of the home page.
    pub iris: Color32,
    /// Hues that only say what something is, never how it is: the sections of the menu and the parts of the PC.
    pub rose: Color32,
    pub peach: Color32,
    pub lime: Color32,
    pub teal: Color32,
    pub sky: Color32,
    pub violet: Color32,
}

pub static P: LazyLock<Palette> = LazyLock::new(|| Palette {
    bg: oklch(0.128, 0.003, 80.0),
    panel: oklch(0.158, 0.004, 80.0),
    card: oklch(0.195, 0.004, 80.0),
    raised: oklch(0.245, 0.005, 80.0),
    line: oklch(0.285, 0.005, 80.0),
    line_strong: oklch(0.37, 0.005, 80.0),
    faint: oklch(0.47, 0.005, 80.0),
    muted: oklch(0.63, 0.006, 80.0),
    soft: oklch(0.70, 0.005, 80.0),
    text: oklch(0.885, 0.003, 80.0),
    strong: oklch(0.975, 0.002, 80.0),
    corona: oklch(0.925, 0.029, 88.0),
    corona_hover: oklch(0.968, 0.016, 88.0),
    ink: oklch(0.158, 0.004, 80.0),
    ok: oklch(0.79, 0.15, 153.0),
    warn: oklch(0.83, 0.15, 80.0),
    bad: oklch(0.71, 0.17, 22.0),
    iris: oklch(0.60, 0.225, 22.0),
    rose: oklch(0.79, 0.095, 0.0),
    peach: oklch(0.81, 0.090, 55.0),
    lime: oklch(0.83, 0.095, 122.0),
    teal: oklch(0.81, 0.085, 185.0),
    sky: oklch(0.79, 0.090, 240.0),
    violet: oklch(0.77, 0.100, 298.0),
});
/// One hue per part of the PC, the same on every page.
pub mod part {
    use super::{Color32, P};
    pub fn cpu() -> Color32 { P.sky }
    pub fn gpu() -> Color32 { P.violet }
    pub fn ram() -> Color32 { P.peach }
    pub fn disk() -> Color32 { P.teal }
    pub fn net() -> Color32 { P.lime }
    pub fn heat() -> Color32 { P.rose }
}

pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}
pub fn display(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("display".into()))
}
pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

/// Read once: every window drawn over a game has a context of its own.
fn fonts() -> FontDefinitions {
    let mut f = FontDefinitions::default();
    // A number that changes must not push what is beside it. Red Hat has digits of equal width right after its usual ones,
    // and egui does not turn features of a font on: the character map points at them, and the 9 gets the width of the others.
    let mut add = |name: &str, bytes: &'static [u8], even: &[(usize, u16, u16)]| {
        let mut b = bytes.to_vec();
        for (at, was, now) in even {
            let here = &mut b[*at..at + 2];
            assert_eq!(here, was.to_be_bytes(), "{name} is another version of the font");
            here.copy_from_slice(&now.to_be_bytes());
        }
        f.font_data.insert(name.into(), Arc::new(FontData::from_owned(b)));
    };
    add("text", include_bytes!("../assets/fonts/RedHatText-400.ttf"), &[(1760, 180, 190)]);
    add("text-500", include_bytes!("../assets/fonts/RedHatText-500.ttf"), &[(1760, 180, 190), (1476, 613, 600)]);
    add("text-600", include_bytes!("../assets/fonts/RedHatText-600.ttf"), &[(1760, 180, 190), (1476, 630, 600)]);
    add("display-600", include_bytes!("../assets/fonts/RedHatDisplay-600.ttf"), &[(1752, 178, 188), (1468, 622, 600)]);
    add("mono", include_bytes!("../assets/fonts/RedHatMono-400.ttf"), &[]);
    // Symbols, Cyrillic, CJK... that Red Hat does not draw come from Windows' own fonts
    let dir = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into())).join("Fonts");
    let mut system = vec![];
    for (name, file) in [("segoe", "segoeui.ttf"), ("symbol", "seguisym.ttf"), ("yahei", "msyh.ttc")] {
        if let Ok(b) = std::fs::read(dir.join(file)) {
            f.font_data.insert(name.into(), Arc::new(FontData::from_owned(b)));
            system.push(name.to_string());
        }
    }
    let base = f.families[&FontFamily::Proportional].clone();
    let base_mono = f.families[&FontFamily::Monospace].clone();
    let chain = |first: &str, rest: &[String]| [vec![first.to_string()], system.clone(), rest.to_vec()].concat();
    f.families.insert(FontFamily::Proportional, chain("text", &base));
    f.families.insert(FontFamily::Name("medium".into()), chain("text-500", &base));
    f.families.insert(FontFamily::Name("semibold".into()), chain("text-600", &base));
    f.families.insert(FontFamily::Name("display".into()), chain("display-600", &base));
    f.families.insert(FontFamily::Monospace, chain("mono", &base_mono));
    f
}

pub fn install(ctx: &egui::Context) {
    static FONTS: LazyLock<FontDefinitions> = LazyLock::new(fonts);
    ctx.set_fonts(FONTS.clone());
    ctx.set_theme(egui::Theme::Dark);
    ctx.add_plugin(crate::motion::Overlays::default());

    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Small, FontId::proportional(11.5)),
            (TextStyle::Body, FontId::proportional(13.0)),
            (TextStyle::Button, medium(12.5)),
            (TextStyle::Heading, display(24.0)),
            (TextStyle::Monospace, mono(12.5)),
        ]
        .into();
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
        s.spacing.interact_size.y = 28.0;
        s.spacing.scroll = egui::style::ScrollStyle::thin();
        let v = &mut s.visuals;
        *v = egui::Visuals::dark();
        v.panel_fill = P.panel;
        v.window_fill = P.card;
        v.window_stroke = Stroke::new(1.0, P.line_strong);
        v.extreme_bg_color = P.bg;
        v.text_edit_bg_color = Some(P.bg);
        v.faint_bg_color = P.card;
        v.selection.bg_fill = P.corona.gamma_multiply(0.20);
        v.selection.stroke = Stroke::new(1.0, P.corona);
        v.hyperlink_color = P.corona;
        v.warn_fg_color = P.warn;
        v.error_fg_color = P.bad;
        let r = CornerRadius::same(8);
        for (w, bg, line, fg) in [
            (&mut v.widgets.noninteractive, P.card, P.line, P.text),
            (&mut v.widgets.inactive, P.card, P.line, P.text),
            (&mut v.widgets.hovered, P.raised, P.line_strong, P.strong),
            (&mut v.widgets.active, P.raised, P.corona, P.strong),
            (&mut v.widgets.open, P.raised, P.line_strong, P.strong),
        ] {
            w.bg_fill = bg;
            w.weak_bg_fill = bg;
            w.bg_stroke = Stroke::new(1.0, line);
            w.fg_stroke = Stroke::new(1.0, fg);
            w.corner_radius = r;
            w.expansion = 0.0;
        }
        // slider rails, check boxes and radio buttons: visible on a card
        v.widgets.inactive.bg_fill = P.line_strong;
        v.slider_trailing_fill = true;
        v.disabled_alpha = 0.7; // what cannot be used now can still be read
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn lum(c: Color32) -> f32 {
        let f = |v: u8| {
            let v = f32::from(v) / 255.0;
            if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
    }
    fn contrast(a: Color32, b: Color32) -> f32 {
        let (x, y) = (lum(a).max(lum(b)), lum(a).min(lum(b)));
        (x + 0.05) / (y + 0.05)
    }
    #[test]
    fn digits_have_one_width() {
        let ctx = egui::Context::default();
        install(&ctx);
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear(); // new fonts count from the next pass on
        let mut all = vec![];
        ctx.run_ui(Default::default(), |ui| {
            for f in [FontId::proportional(20.0), medium(20.0), semibold(20.0), display(20.0), mono(20.0)] {
                all.push(('0'..='9').map(|c| ui.ctx().fonts_mut(|x| x.glyph_width(&f, c))).collect::<Vec<f32>>());
            }
        }).textures_delta.clear();
        assert!(all.iter().all(|w| w[0] > 5.0 && w.iter().all(|x| (x - w[0]).abs() < 0.02)), "{all:?}");
    }
    #[test]
    fn text_is_readable_on_every_surface() {
        for bg in [P.bg, P.panel, P.card, P.raised] {
            for fg in [P.muted, P.soft, P.text, P.strong, P.ok, P.warn, P.bad, P.rose, P.peach, P.lime, P.teal, P.sky, P.violet] {
                assert!(contrast(fg, bg) >= 4.5, "{fg:?} on {bg:?}: {}", contrast(fg, bg));
            }
        }
        assert!(contrast(P.ink, P.corona) > 10.0);
    }
}
