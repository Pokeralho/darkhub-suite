//! Units, typed numbers, number bases, dates, cron and colours: the arithmetic behind DevTools.
use dh_core::i18n::I18n;

/// Category, unit it starts from, unit it goes to, units (id, Portuguese name, factor to the base of the category).
type Category = (&'static str, &'static str, &'static str, &'static [(&'static str, &'static str, f64)]);
const PI: f64 = std::f64::consts::PI;
const IN: f64 = 0.0254;
const FT: f64 = 0.3048;
const MI: f64 = 1609.344;
pub const CATEGORIES: &[Category] = &[
    ("temperature", "C", "F", &[("C", "Celsius (°C)", 0.0), ("F", "Fahrenheit (°F)", 0.0), ("K", "Kelvin (K)", 0.0)]),
    ("data", "MB", "GB", &[("bit", "bit (b)", 0.125), ("B", "byte (B)", 1.0), ("KB", "KB (10^3)", 1e3), ("MB", "MB (10^6)", 1e6), ("GB", "GB (10^9)", 1e9), ("TB", "TB (10^12)", 1e12), ("KiB", "KiB (2^10)", 1024.0), ("MiB", "MiB (2^20)", 1048576.0), ("GiB", "GiB (2^30)", 1073741824.0), ("TiB", "TiB (2^40)", 1099511627776.0)]),
    ("datarate", "Mbps", "MBps", &[("bps", "bit/s", 1.0), ("Kbps", "Kbit/s", 1e3), ("Mbps", "Mbit/s (Mbps)", 1e6), ("Gbps", "Gbit/s (Gbps)", 1e9), ("Bps", "byte/s (B/s)", 8.0), ("KBps", "KB/s", 8e3), ("MBps", "MB/s", 8e6), ("GBps", "GB/s", 8e9), ("MiBps", "MiB/s", 8388608.0), ("GiBps", "GiB/s", 8589934592.0)]),
    ("length", "km", "mi", &[("mm", "milímetro (mm)", 1e-3), ("cm", "centímetro (cm)", 1e-2), ("m", "metro (m)", 1.0), ("km", "quilômetro (km)", 1e3), ("in", "polegada (in)", IN), ("ft", "pé (ft)", FT), ("yd", "jarda (yd)", 0.9144), ("mi", "milha (mi)", MI), ("nmi", "milha náutica", 1852.0)]),
    ("mass", "kg", "lb", &[("mg", "miligrama (mg)", 1e-6), ("g", "grama (g)", 1e-3), ("kg", "quilograma (kg)", 1.0), ("t", "tonelada (t)", 1000.0), ("oz", "onça (oz)", 0.028349523125), ("lb", "libra (lb)", 0.45359237), ("st", "stone (st)", 6.35029318)]),
    ("time", "h", "min", &[("ns", "nanossegundo", 1e-9), ("us", "microssegundo", 1e-6), ("ms", "milissegundo", 1e-3), ("s", "segundo", 1.0), ("min", "minuto", 60.0), ("h", "hora", 3600.0), ("d", "dia", 86400.0), ("wk", "semana", 604800.0), ("yr", "ano (365 d)", 31536000.0)]),
    ("speed", "kmh", "mph", &[("ms", "m/s", 1.0), ("kmh", "km/h", 1.0 / 3.6), ("mph", "mph", 0.44704), ("kn", "nó (kn)", 1852.0 / 3600.0), ("fps", "ft/s", FT)]),
    ("area", "m2", "ft2", &[("mm2", "mm²", 1e-6), ("cm2", "cm²", 1e-4), ("m2", "m²", 1.0), ("km2", "km²", 1e6), ("ha", "hectare (ha)", 1e4), ("in2", "in²", IN * IN), ("ft2", "ft²", FT * FT), ("ac", "acre", 4046.8564224), ("mi2", "mi²", MI * MI)]),
    ("volume", "l", "galus", &[("ml", "mililitro (mL)", 1e-3), ("l", "litro (L)", 1.0), ("m3", "m³", 1000.0), ("tsp", "colher de chá (US)", 0.00492892159375), ("tbsp", "colher de sopa (US)", 0.01478676478125), ("cup", "xícara (US)", 0.2365882365), ("floz", "fl oz (US)", 0.0295735295625), ("galus", "galão (US)", 3.785411784), ("galuk", "galão (UK)", 4.54609)]),
    ("energy", "kwh", "mj", &[("j", "joule (J)", 1.0), ("kj", "quilojoule (kJ)", 1e3), ("mj", "megajoule (MJ)", 1e6), ("cal", "caloria (cal)", 4.184), ("kcal", "quilocaloria (kcal)", 4184.0), ("wh", "Wh", 3600.0), ("kwh", "kWh", 3.6e6), ("ev", "elétron-volt (eV)", 1.602176634e-19), ("btu", "BTU", 1055.05585262)]),
    ("pressure", "bar", "psi", &[("pa", "pascal (Pa)", 1.0), ("kpa", "kPa", 1e3), ("bar", "bar", 1e5), ("atm", "atm", 101325.0), ("psi", "psi", 6894.757293168), ("mmhg", "mmHg", 133.322387415)]),
    ("angle", "deg", "rad", &[("deg", "grau (°)", PI / 180.0), ("rad", "radiano (rad)", 1.0), ("grad", "grado (gon)", PI / 200.0), ("turn", "volta", 2.0 * PI), ("arcmin", "minuto de arco", PI / 10800.0)]),
    ("frequency", "mhz", "ghz", &[("hz", "Hz", 1.0), ("khz", "kHz", 1e3), ("mhz", "MHz", 1e6), ("ghz", "GHz", 1e9), ("rpm", "rpm", 1.0 / 60.0)]),
];

pub fn unit_name<'a>(t: &'a I18n, cat: &str, u: &(&'static str, &'static str, f64)) -> String {
    let key = format!("devx.u.{cat}.{}", u.0);
    let s = t.t(&key);
    if s == key { u.1.into() } else { s.into() }
}

pub fn convert(cat: &str, from: &str, to: &str, v: f64) -> f64 {
    if cat == "temperature" {
        let c = match from { "F" => (v - 32.0) * 5.0 / 9.0, "K" => v - 273.15, _ => v };
        return match to { "F" => c * 9.0 / 5.0 + 32.0, "K" => c + 273.15, _ => c };
    }
    let f = |id| CATEGORIES.iter().find(|c| c.0 == cat).and_then(|c| c.3.iter().find(|u| u.0 == id)).map_or(f64::NAN, |u| u.2);
    v * f(from) / f(to)
}

/// 12 significant digits, without the noise of binary fractions.
pub fn number(n: f64) -> String {
    if !n.is_finite() {
        return "--".into();
    }
    let r: f64 = format!("{n:.11e}").parse().unwrap_or(n);
    if r != 0.0 && !(1e-6..1e15).contains(&r.abs()) { format!("{r:e}") } else { format!("{}", r + 0.0) }
}

/// One typed number: "." or "," as the decimal mark, with or without grouping. None for "12abc" or "1.2.3".
/// One mark before exactly three digits is ambiguous: grouping when it is the language's own ("1,500" in English, "1.500" in
/// Portuguese), decimal otherwise. The page then shows how it was read.
pub fn parse(text: &str, english: bool) -> Option<f64> {
    let mut s: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let (dots, commas) = (s.matches('.').count(), s.matches(',').count());
    let lone = ambiguous(&s) && (commas == 1) == english;
    let group = match () {
        _ if dots > 0 && commas > 0 => Some(if s.rfind(',') > s.rfind('.') { '.' } else { ',' }),
        _ if dots > 1 || lone && dots == 1 => Some('.'),
        _ if commas > 1 || lone => Some(','),
        _ => None,
    };
    if let Some(g) = group {
        let int = s.trim_start_matches(['+', '-']).split(['e', 'E', if g == '.' { ',' } else { '.' }]).next()?.to_string();
        let mut p = int.split(g);
        if !p.next().is_some_and(|x| digits(x) && x.len() < 4) || !p.all(|x| digits(x) && x.len() == 3) || s.matches(g).count() != int.matches(g).count() {
            return None;
        }
        s = s.replace(g, "");
    }
    s = s.replace(',', ".");
    // Rust also reads "inf" and "nan"
    s.bytes().all(|b| b.is_ascii_digit() || b"+-.eE".contains(&b)).then(|| s.parse().ok()).flatten().filter(|n: &f64| n.is_finite())
}

/// "1.500" or "1,500": a thousand and a half, or one and a half.
pub fn ambiguous(text: &str) -> bool {
    let s: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    s.trim_start_matches(['+', '-']).split_once(['.', ',']).is_some_and(|(a, b)| digits(a) && !a.starts_with('0') && a.len() < 4 && digits(b) && b.len() == 3)
}

/// X in "A is to B as C is to X", or "A x B = C x X" when inverse.
pub fn rule_of_three(a: f64, b: f64, c: f64, inverse: bool) -> Option<f64> {
    Some(if inverse { a * b / c } else { b * c / a }).filter(|x| x.is_finite())
}

/// A whole number of any size from one base to another; the prefixes 0x, 0b and 0o are accepted.
pub fn rebase(text: &str, from: u32, to: u32) -> Option<String> {
    let s: String = text.chars().filter(|c| !c.is_whitespace() && *c != '_').collect::<String>().to_lowercase();
    let (neg, s) = s.strip_prefix('-').map_or((false, s.as_str()), |r| (true, r));
    let s = s.strip_prefix(match from { 16 => "0x", 2 => "0b", 8 => "0o", _ => " " }).unwrap_or(s);
    // shortcut: the conversion is quadratic, so 4096 digits is the limit
    if s.is_empty() || s.len() > 4096 {
        return None;
    }
    let d: Option<Vec<u32>> = s.chars().map(|c| c.to_digit(from)).collect();
    let out: String = crate::ciphers::rebase(d?.into_iter(), from, to).into_iter().filter_map(|d| char::from_digit(d.into(), to)).collect::<String>().to_uppercase();
    Some(if out.is_empty() { "0".into() } else if neg { format!("-{out}") } else { out })
}

// ---- dates ----

use chrono::{DateTime, Datelike, Days, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};

pub fn iso(ms: i64) -> Option<String> {
    Some(DateTime::<Utc>::from_timestamp_millis(ms)?.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}
pub fn local(ms: i64) -> Option<String> {
    Some(DateTime::<Utc>::from_timestamp_millis(ms)?.with_timezone(&Local).format("%Y-%m-%d %H:%M:%S").to_string())
}
/// ISO 8601 to milliseconds. Without an offset it is UTC, as the field says.
pub fn from_iso(text: &str) -> Option<i64> {
    let s = text.trim().replace(',', ".");
    if let Ok(d) = DateTime::parse_from_rfc3339(&s).or_else(|_| DateTime::parse_from_rfc2822(text.trim())).or_else(|_| DateTime::parse_from_str(&s, "%Y-%m-%dT%H:%M:%S%.f%z")).or_else(|_| DateTime::parse_from_str(&s.replace(['Z', 'z'], "+0000"), "%Y-%m-%dT%H:%M%z")) {
        return Some(d.timestamp_millis());
    }
    let day = match s.len() { 4 => format!("{s}-01-01"), 7 => format!("{s}-01"), _ => s.clone() };
    if let Ok(d) = NaiveDate::parse_from_str(&day, "%Y-%m-%d") {
        return Some(d.and_time(NaiveTime::MIN).and_utc().timestamp_millis());
    }
    let s = s.replacen(' ', "T", 1);
    ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M"].iter().find_map(|f| NaiveDateTime::parse_from_str(&s, f).ok()).map(|d| d.and_utc().timestamp_millis())
}

// ---- cron ----

const RANGES: [(u32, u32); 5] = [(0, 59), (0, 23), (1, 31), (1, 12), (0, 7)];
pub struct Cron {
    fields: Vec<String>,
    /// The values each field allows, in order.
    on: Vec<Vec<u32>>,
}
impl Cron {
    pub fn parse(expr: &str, t: &I18n) -> Result<Self, String> {
        let e = expr.trim().to_lowercase();
        let e = match e.as_str() {
            "@hourly" => "0 * * * *",
            "@daily" | "@midnight" => "0 0 * * *",
            "@weekly" => "0 0 * * 0",
            "@monthly" => "0 0 1 * *",
            "@yearly" | "@annually" => "0 0 1 1 *",
            e => e,
        };
        let fields: Vec<String> = e.split_whitespace().map(Into::into).collect();
        if fields.len() != 5 {
            return Err(t.t("devx.cron.fields").into());
        }
        let on = fields.iter().enumerate().map(|(i, f)| Self::field(f, i, t)).collect::<Result<_, _>>()?;
        Ok(Self { fields, on })
    }

    fn field(field: &str, i: usize, t: &I18n) -> Result<Vec<u32>, String> {
        let (lo, hi) = RANGES[i];
        let name = format!("devx.cron.f{i}");
        let bad = |key: &str, v: &str| t.t(key).replace("{f}", t.t(&name)).replace("{v}", v);
        let num = |s: &str| {
            let names: &[&str] = match i { 3 => &["", "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"], 4 => &["sun", "mon", "tue", "wed", "thu", "fri", "sat"], _ => &[] };
            let named = names.iter().position(|n| *n == s && !s.is_empty()).map(|n| n as u32);
            named.or_else(|| s.parse().ok()).filter(|n| (lo..=hi).contains(n)).ok_or_else(|| bad("devx.cron.badValue", s))
        };
        let mut out = std::collections::BTreeSet::new();
        for part in field.split(',') {
            let (range, step) = part.split_once('/').map_or((part, None), |(r, s)| (r, Some(s)));
            let by = match step { None => 1, Some(s) => s.parse::<u32>().ok().filter(|s| *s > 0).ok_or_else(|| bad("devx.cron.badStep", s))? };
            let (a, b) = match range.split_once('-') {
                _ if range == "*" || range == "?" => (lo, if i == 4 { 6 } else { hi }),
                Some((a, b)) => (num(a)?, num(b)?),
                None => { let a = num(range)?; (a, if step.is_some() { hi } else { a }) }
            };
            if a > b {
                return Err(bad("devx.cron.badRange", range));
            }
            out.extend((a..=b).step_by(by as usize).map(|v| if i == 4 && v == 7 { 0 } else { v }));
        }
        Ok(out.into_iter().collect())
    }

    fn star(&self, i: usize) -> bool {
        self.fields[i] == "*" || self.fields[i] == "?"
    }

    pub fn explain(&self, t: &I18n) -> String {
        let join = |v: Vec<String>| match v.split_last() {
            Some((last, rest)) if !rest.is_empty() => format!("{} {} {last}", rest.join(", "), t.t("devx.cron.and")),
            _ => v.concat(),
        };
        let nums = |v: &[u32]| join(v.iter().map(u32::to_string).collect());
        let [mins, hours, doms, months, dows] = &self.on[..] else { return String::new() };
        let every = |i: usize| self.fields[i].strip_prefix("*/");
        let all = |i: usize| self.star(i) || self.on[i].len() as u32 == if i == 4 { 7 } else { RANGES[i].1 - RANGES[i].0 + 1 };
        let mut out = vec![match () {
            _ if self.star(0) && self.star(1) => t.t("devx.cron.everyMin").into(),
            // a step past the end of the clock ("*/90") only happens at 0
            _ if every(0).is_some() && mins.len() > 1 && self.star(1) => t.t("devx.cron.everyN").replace("{n}", every(0).unwrap_or_default()),
            _ if self.star(1) => t.t("devx.cron.minOfHour").replace("{m}", &nums(mins)),
            _ if all(0) => format!("{} {}", t.tx("A cada minuto das horas", "Every minute of hours"), nums(hours)),
            _ if every(1).is_some() && hours.len() > 1 && mins.len() == 1 => t.t("devx.cron.minEveryH").replace("{m}", &nums(mins)).replace("{n}", every(1).unwrap_or_default()),
            _ if mins.len() * hours.len() <= 6 => t.t("devx.cron.at").replace("{t}", &join(hours.iter().flat_map(|h| mins.iter().map(move |m| format!("{h:02}:{m:02}"))).collect())),
            _ => t.t("devx.cron.minHours").replace("{m}", &nums(mins)).replace("{h}", &nums(hours)),
        }];
        if !all(2) {
            out.push(t.t("devx.cron.doms").replace("{d}", &nums(doms)));
        }
        if !all(4) {
            out.push(if dows[..] == [1, 2, 3, 4, 5] { t.t("devx.cron.weekdays").into() } else { t.t("devx.cron.dows").replace("{d}", &join(dows.iter().map(|d| t.t(&format!("devx.cron.d{d}")).to_string()).collect())) });
        }
        if !all(3) {
            out.push(t.t("devx.cron.months").replace("{m}", &join(months.iter().map(|m| t.t(&format!("devx.cron.m{m}")).to_string()).collect())));
        }
        out.join(", ")
    }

    /// The next times after `from`, on the clock of this PC. Goes day by day for 30 years, so 29 February is found too.
    pub fn next(&self, from: NaiveDateTime, count: usize) -> Vec<NaiveDateTime> {
        let day_ok = |d: NaiveDate| {
            let (dom, dow) = (self.on[2].contains(&d.day()), self.on[4].contains(&d.weekday().num_days_from_sunday()));
            // cron's own rule: with both fields given, either is enough; one that starts with a star ("*/2" too) is not "given"
            let open = |i: usize| self.fields[i].starts_with(['*', '?']);
            self.on[3].contains(&d.month()) && if open(2) || open(4) { dom && dow } else { dom || dow }
        };
        (0..366 * 30).filter_map(|i| from.date().checked_add_days(Days::new(i))).filter(|d| day_ok(*d))
            .flat_map(|d| self.on[1].iter().flat_map(move |h| self.on[0].iter().filter_map(move |m| d.and_hms_opt(*h, *m, 0))))
            // a time skipped by daylight saving does not exist that day
            .filter(|x| *x > from && Local.from_local_datetime(x).earliest().is_some()).take(count).collect()
    }
}

// ---- colours: red, green, blue and alpha from 0 to 1 ----

pub type Rgba = [f64; 4];

/// Hue 0..360, saturation and value 0..1.
pub fn hsv([r, g, b, _]: Rgba) -> [f64; 3] {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = if d == 0.0 { 0.0 } else if max == r { (g - b) / d } else if max == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
    [(h * 60.0).rem_euclid(360.0), if max == 0.0 { 0.0 } else { d / max }, max]
}
pub fn from_hsv([h, s, v]: [f64; 3], a: f64) -> Rgba {
    let f = |n: f64| { let k = (n + h / 60.0).rem_euclid(6.0); v - v * s * k.min(4.0 - k).clamp(0.0, 1.0) };
    [f(5.0), f(3.0), f(1.0), a]
}

pub fn hex(c: Rgba) -> String {
    c.iter().take(if c[3] < 1.0 { 4 } else { 3 }).fold("#".into(), |s, v| format!("{s}{:02X}", (v.clamp(0.0, 1.0) * 255.0).round() as u8))
}
fn from_hex(s: &str) -> Option<Rgba> {
    let s = s.strip_prefix('#').unwrap_or(s);
    let d: Vec<u32> = s.chars().map(|c| c.to_digit(16)).collect::<Option<_>>()?;
    let v: Vec<f64> = match d.len() { 3 | 4 => d.iter().map(|x| f64::from(x * 17) / 255.0).collect(), 6 | 8 => d.chunks(2).map(|x| f64::from(x[0] * 16 + x[1]) / 255.0).collect(), _ => return None };
    Some([v[0], v[1], v[2], v.get(3).copied().unwrap_or(1.0)])
}

/// Reads HEX, rgb(), hsl(), hsv() and cmyk(), with or without alpha.
pub fn color(text: &str) -> Option<Rgba> {
    let s = text.trim().to_lowercase();
    if let Some(c) = from_hex(&s) {
        return Some(c);
    }
    let (kind, rest) = s.split_once('(')?;
    let parts: Vec<&str> = rest.strip_suffix(')')?.split([' ', ',', '/']).filter(|p| !p.is_empty()).collect();
    // `of` is the full scale of a plain number; "50%" is always half
    let n = |i: usize, of: f64| -> Option<f64> {
        let p = parts.get(i)?;
        let (v, of) = p.strip_suffix('%').map_or((*p, of), |v| (v, 100.0));
        v.trim_end_matches("deg").parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| v / of)
    };
    let (kind, len) = (kind.trim().trim_end_matches('a'), if kind.trim() == "cmyk" { 4 } else { 3 });
    let a = if parts.len() > len { n(len, 1.0)?.clamp(0.0, 1.0) } else { 1.0 };
    let u = |i: usize, of: f64| Some(n(i, of)?.clamp(0.0, 1.0));
    match kind.trim() {
        "rgb" => Some([u(0, 255.0)?, u(1, 255.0)?, u(2, 255.0)?, a]),
        "hsv" => Some(from_hsv([n(0, 1.0)?, u(1, 100.0)?, u(2, 100.0)?], a)),
        "hsl" => {
            let (h, s, l) = (n(0, 1.0)?, u(1, 100.0)?, u(2, 100.0)?);
            let v = l + s * l.min(1.0 - l);
            Some(from_hsv([h, if v == 0.0 { 0.0 } else { 2.0 * (1.0 - l / v) }, v], a))
        }
        "cmyk" => {
            let k = 1.0 - u(3, 100.0)?;
            Some([(1.0 - u(0, 100.0)?) * k, (1.0 - u(1, 100.0)?) * k, (1.0 - u(2, 100.0)?) * k, a])
        }
        _ => None,
    }
}

/// The same colour written as HEX, RGB, HSL, HSV and CMYK.
pub fn written(c: Rgba) -> [(&'static str, String); 5] {
    let alpha = (c[3] * 100.0).round() / 100.0;
    let (a, tail) = if c[3] < 1.0 { ("a", format!(", {alpha}")) } else { ("", String::new()) };
    let r = |v: f64| v.round() as i64;
    let p = |v: f64| r(v * 100.0);
    let [h, s, v] = hsv(c);
    let l = v * (1.0 - s / 2.0);
    let sl = if l <= 0.0 || l >= 1.0 { 0.0 } else { (v - l) / l.min(1.0 - l) };
    let ink = |x: f64| if v == 0.0 { 0.0 } else { (v - x) / v };
    let h = r(h) % 360;
    [
        ("HEX", hex(c)),
        ("RGB", format!("rgb{a}({}, {}, {}{tail})", r(c[0] * 255.0), r(c[1] * 255.0), r(c[2] * 255.0))),
        ("HSL", format!("hsl{a}({h}, {}%, {}%{tail})", p(sl), p(l))),
        ("HSV", format!("hsv({h}, {}%, {}%)", p(s), p(v))),
        ("CMYK", format!("cmyk({}%, {}%, {}%, {}%)", p(ink(c[0])), p(ink(c[1])), p(ink(c[2])), p(1.0 - v))),
    ]
}

/// WCAG 2 contrast of a colour (which may be transparent) over an opaque one: 1 to 21.
pub fn contrast(c: Rgba, over: Rgba) -> f64 {
    let lum = |c: Rgba| { let f = |v: f64| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }; 0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2]) };
    let mix = |i: usize| c[i] * c[3] + over[i] * (1.0 - c[3]);
    let (a, b) = (lum([mix(0), mix(1), mix(2), 1.0]), lum(over));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;

    #[test]
    fn units() {
        for (cat, f, t, v, want) in [("temperature", "C", "F", 100.0, "212"), ("temperature", "F", "K", 32.0, "273.15"), ("data", "GiB", "MB", 1.0, "1073.741824"), ("datarate", "Mbps", "MBps", 100.0, "12.5"), ("length", "km", "mi", 1.0, "0.621371192237"), ("energy", "ev", "j", 1.0, "1.602176634e-19"), ("data", "TB", "bit", 1000.0, "8e15")] {
            assert_eq!(number(convert(cat, f, t, v)), want, "{cat}");
        }
        for (c, a, b, units) in CATEGORIES {
            assert!(units.iter().any(|u| u.0 == *a) && units.iter().any(|u| u.0 == *b), "{c}");
        }
        assert_eq!((number(0.1 + 0.2), number(-0.0), rule_of_three(2.0, 4.0, 3.0, false), rule_of_three(0.0, 4.0, 3.0, false)), ("0.3".into(), "0".into(), Some(6.0), None));
    }
    #[test]
    fn typed_numbers() {
        for (s, en, want) in [("1.234,5", false, Some(1234.5)), ("1,234.5", false, Some(1234.5)), ("1,234", true, Some(1234.0)), ("1,234", false, Some(1.234)), ("1.500", false, Some(1500.0)), ("-1.500", false, Some(-1500.0)), ("1.500", true, Some(1.5)), ("1.5", false, Some(1.5)), ("0.500", false, Some(0.5)), ("1500.250", false, Some(1500.25)), ("1.500,75", false, Some(1500.75)), ("0,234", true, Some(0.234)), ("1 234.5", true, Some(1234.5)), ("-1.5e3", false, Some(-1500.0)), ("1.234.567", false, Some(1234567.0)), (",5", false, Some(0.5)), ("1.2.3", false, None), ("12abc", false, None), ("inf", false, None), ("1,23,456.7", true, None), ("1.5,234", true, None), ("", false, None), ("1,234.5,6", false, None)] {
            assert_eq!(parse(s, en), want, "{s}");
        }
        assert!(ambiguous("1.500") && ambiguous("-12,345") && !["1.5", "0.500", "1500.250", "1.500.000", "1.500,5", ""].iter().any(|s| ambiguous(s)));
    }
    #[test]
    fn bases() {
        assert_eq!(rebase("-0xFFFFFFFFFFFFFFFFFFFFFFFF", 16, 10).unwrap(), "-79228162514264337593543950335");
        assert_eq!((rebase("1010_1010", 2, 16), rebase("00", 10, 2), rebase("0", 8, 10)), (Some("AA".into()), Some("0".into()), Some("0".into())));
        assert_eq!((rebase("12", 2, 10), rebase("", 10, 2), rebase("--1", 10, 2)), (None, None, None));
    }
    #[test]
    fn dates() {
        assert_eq!(iso(1_700_000_000_123).unwrap(), "2023-11-14T22:13:20.123Z");
        for s in ["2023-11-14T22:13:20Z", "2023-11-14 22:13:20", "2023-11-14T19:13:20-03:00", "Tue, 14 Nov 2023 22:13:20 GMT"] {
            assert_eq!(from_iso(s), Some(1_700_000_000_000), "{s}");
        }
        assert_eq!((from_iso("1970"), from_iso("1970-01-02"), from_iso("2023-02-30"), from_iso("é"), iso(i64::MAX)), (Some(0), Some(86_400_000), None, None, None));
    }
    #[test]
    fn cron() {
        let t = I18n::new(Lang::En);
        let c = |s: &str| Cron::parse(s, &t);
        for (s, want) in [("*/15 * * * *", "Every 15 minutes"), ("0 9 * * mon-fri", "At 09:00, Monday to Friday"), ("30 8,18 1 jan *", "At 08:30 and 18:30, on day(s) 1 of the month, in January"), ("@weekly", "At 00:00, on Sunday"), ("5 */2 * * *", "At minute 5, every 2 hours"), ("* 9,10 * * *", "Every minute of hours 9 and 10"), ("0 */30 * * *", "At 00:00")] {
            assert_eq!(c(s).unwrap().explain(&t), want);
        }
        assert_eq!(c("*/90 * * * *").unwrap().explain(&t), c("0 * * * *").unwrap().explain(&t));
        for s in ["* * * *", "60 * * * *", "*/0 * * * *", "5-1 * * * *", "a * * * *", "0 0 * * 8", "1- * * * *"] {
            assert!(c(s).is_err(), "{s}");
        }
        let from = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap().and_hms_opt(12, 0, 0).unwrap();
        let next = |s| c(s).unwrap().next(from, 2).iter().map(|d| d.format("%Y-%m-%d %H:%M").to_string()).collect::<Vec<_>>();
        assert_eq!(next("0 12 29 2 *"), ["2028-02-29 12:00", "2032-02-29 12:00"]);
        assert_eq!(next("0 12 13 * 5"), ["2026-01-02 12:00", "2026-01-09 12:00"]); // Friday or the 13th
        assert_eq!(next("0 12 */2 * 1"), ["2026-01-05 12:00", "2026-01-19 12:00"]); // odd days that are Mondays
        assert_eq!(next("0 12 * * 7"), ["2026-01-04 12:00", "2026-01-11 12:00"]);
        assert!(next("0 0 31 2 *").is_empty());
    }
    #[test]
    fn colors() {
        let c = color("#3366CC80").unwrap();
        let w = written(c).map(|x| x.1);
        assert_eq!(w, ["#3366CC80", "rgba(51, 102, 204, 0.5)", "hsla(220, 60%, 50%, 0.5)", "hsv(220, 75%, 80%)", "cmyk(75%, 50%, 0%, 20%)"]);
        for s in ["rgb(51 102 204)", "hsl(220, 60%, 50%)", "hsv(220,75%,80%)", "cmyk(75%, 50%, 0%, 20%)", "36c"] {
            assert_eq!(hex(color(s).unwrap()), "#3366CC", "{s}");
        }
        for s in ["", "#12", "rgb(1,2)", "xyz(1,2,3)", "#gggggg", "rgb(a,b,c)", "é"] {
            assert!(color(s).is_none(), "{s}");
        }
        for h in 0..36 {
            let c = from_hsv([f64::from(h) * 10.0, 0.6, 0.7], 1.0);
            assert!((hsv(c)[0] - f64::from(h) * 10.0).abs() < 1e-9);
        }
        let (w, b) = (color("fff").unwrap(), color("000").unwrap());
        assert!((contrast(w, b) - 21.0).abs() < 1e-9 && (contrast([0.0, 0.0, 0.0, 0.0], w) - 1.0).abs() < 1e-9);
        assert!((contrast(color("#767676").unwrap(), w) - 4.54).abs() < 0.01);
    }
}
