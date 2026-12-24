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
}

pub static P: LazyLock<Palette> = LazyLock::new(|| Palette {
    bg: oklch(0.128, 0.003, 80.0),
    panel: oklch(0.158, 0.004, 80.0),
    card: oklch(0.180, 0.004, 80.0),
    raised: oklch(0.225, 0.005, 80.0),
    line: oklch(0.250, 0.005, 80.0),
    line_strong: oklch(0.34, 0.005, 80.0),
    faint: oklch(0.47, 0.005, 80.0),
    muted: oklch(0.605, 0.006, 80.0),
    soft: oklch(0.67, 0.005, 80.0),
    text: oklch(0.885, 0.003, 80.0),
    strong: oklch(0.975, 0.002, 80.0),
    corona: oklch(0.925, 0.029, 88.0),
    corona_hover: oklch(0.968, 0.016, 88.0),
    ink: oklch(0.158, 0.004, 80.0),
    ok: oklch(0.79, 0.15, 153.0),
    warn: oklch(0.83, 0.15, 80.0),
    bad: oklch(0.71, 0.17, 22.0),
});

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

pub fn install(ctx: &egui::Context) {
    let mut f = FontDefinitions::default();
    let mut add = |name: &str, bytes: &'static [u8]| {
        f.font_data.insert(name.into(), Arc::new(FontData::from_static(bytes)));
    };
    add("text", include_bytes!("../assets/fonts/RedHatText-400.ttf"));
    add("text-500", include_bytes!("../assets/fonts/RedHatText-500.ttf"));
    add("text-600", include_bytes!("../assets/fonts/RedHatText-600.ttf"));
    add("display-600", include_bytes!("../assets/fonts/RedHatDisplay-600.ttf"));
    add("mono", include_bytes!("../assets/fonts/RedHatMono-400.ttf"));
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
    ctx.set_fonts(f);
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
    fn text_is_readable_on_every_surface() {
        for bg in [P.bg, P.panel, P.card] {
            for fg in [P.muted, P.soft, P.text, P.strong, P.ok, P.warn, P.bad] {
                assert!(contrast(fg, bg) >= 4.5, "{fg:?} on {bg:?}: {}", contrast(fg, bg));
            }
        }
        assert!(contrast(P.ink, P.corona) > 10.0);
    }
}
