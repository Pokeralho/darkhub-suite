//! The colours of a theme: `oklch(L C H)` or `#rrggbb`, and the forms that a shader and Windows want them in.

/// Lightness 0..1, chroma, hue in degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colour {
    pub l: f32,
    pub c: f32,
    pub h: f32,
}
impl Colour {
    pub fn parse(s: &str) -> Option<Self> {
        if let Some(hex) = s.strip_prefix('#') {
            let n = u32::from_str_radix(hex, 16).ok().filter(|_| hex.len() == 6)?;
            return Some(Self::from_srgb([(n >> 16) as u8, (n >> 8) as u8, n as u8]));
        }
        let mut n = s.strip_prefix("oklch(")?.strip_suffix(')')?.split_whitespace().map(|x| x.parse::<f32>().ok().filter(|v| v.is_finite()));
        let (l, c, h) = (n.next()??, n.next()??, n.next()??);
        (n.next().is_none() && (0.0..=1.0).contains(&l) && (0.0..=0.5).contains(&c) && (0.0..=360.0).contains(&h)).then_some(Self { l, c, h })
    }
    /// What a shader adds and multiplies: red, green and blue without the curve of the screen, 0..1.
    pub fn linear(self) -> [f32; 3] {
        let (a, b) = (self.c * self.h.to_radians().cos(), self.c * self.h.to_radians().sin());
        let l = (self.l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
        let m = (self.l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
        let s = (self.l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
        [4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s, -1.268_438 * l + 2.609_757_4 * m - 0.341_319_4 * s, -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s].map(|x| x.clamp(0.0, 1.0))
    }
    pub fn srgb(self) -> [u8; 3] {
        self.linear().map(|x| ((if x <= 0.003_130_8 { 12.92 * x } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 }) * 255.0).round() as u8)
    }
    fn from_srgb(v: [u8; 3]) -> Self {
        let [r, g, b] = v.map(|x| {
            let x = f32::from(x) / 255.0;
            if x <= 0.040_45 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
        });
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        let (a, y) = (1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s, 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s);
        Self { l: 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s, c: a.hypot(y), h: y.atan2(a).to_degrees().rem_euclid(360.0) }
    }
    fn at(self, l: f32) -> [u8; 3] {
        // near white and near black there is less room for colour
        Self { l, c: self.c * (1.0 - ((l - self.l).abs() * 0.6)), h: self.h }.srgb()
    }

    /// The eight colours that Windows keeps for an accent, from light to dark: three lighter, itself, three darker, and one
    /// that nothing uses any more. Red, green, blue and a zero each.
    pub fn accent(self) -> [u8; 32] {
        let up = |k: f32| self.at(self.l + (1.0 - self.l) * k);
        let down = |k: f32| self.at(self.l * k);
        let all = [up(0.75), up(0.5), up(0.25), self.srgb(), down(0.84), down(0.66), down(0.46), self.srgb()];
        let mut b = [0; 32];
        for (to, [r, g, bl]) in b.chunks_exact_mut(4).zip(all) {
            to[..3].copy_from_slice(&[r, g, bl]);
        }
        b
    }
}
/// `k` of the way from one colour to the other.
pub fn mix(a: [u8; 3], b: [u8; 3], k: f32) -> [u8; 3] {
    std::array::from_fn(|n| (f32::from(a[n]) + (f32::from(b[n]) - f32::from(a[n])) * k).round() as u8)
}
/// The order in which Windows writes a colour in one number: alpha, blue, green, red.
pub fn abgr([r, g, b]: [u8; 3]) -> u32 {
    u32::from_be_bytes([0xFF, b, g, r])
}
pub fn argb([r, g, b]: [u8; 3], alpha: u8) -> u32 {
    u32::from_be_bytes([alpha, r, g, b])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_read_or_refused() {
        assert_eq!(Colour::parse("oklch(0.925 0.029 88)"), Some(Colour { l: 0.925, c: 0.029, h: 88.0 }));
        for bad in ["", "red", "oklch(0.9 0.1)", "oklch(0.9 0.1 20 3)", "oklch(2 0.1 20)", "oklch(NaN 0 0)", "#12345", "#gg0000", "url(x)"] {
            assert_eq!(Colour::parse(bad), None, "{bad}");
        }
        for hex in ["#000000", "#ffffff", "#ff0000", "#1f8a70", "#0a0a0c"] {
            let [r, g, b] = Colour::parse(hex).unwrap().srgb();
            assert_eq!(format!("#{r:02x}{g:02x}{b:02x}"), hex);
        }
    }
    #[test]
    fn an_accent_goes_from_light_to_dark() {
        for c in ["#0078d4", "#ece2cd", "#c50f1f"] {
            let c = Colour::parse(c).unwrap();
            let p = c.accent();
            let sum = |n: usize| p[n * 4..n * 4 + 3].iter().map(|x| u32::from(*x)).sum::<u32>();
            assert!((0..6).all(|n| sum(n) > sum(n + 1)), "{p:?}");
            assert_eq!(p[12..15], c.srgb());
        }
        assert_eq!((abgr([1, 2, 3]), argb([1, 2, 3], 0xC4)), (0xFF03_0201, 0xC401_0203));
    }
}
