use crate::ciphers::{hashes, transform};
use crate::convert::{self, CATEGORIES, Rgba};
use crate::vault::below;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::{Cx, settings, ui};
use eframe::egui::{self, RichText, Sense, Ui, vec2};

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn url_encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

pub fn url_decode(s: &str) -> Result<String, String> {
    let b = s.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        if b[i] == b'%' {
            let h = b.get(i + 1..i + 3).filter(|h| h.iter().all(u8::is_ascii_hexdigit)).and_then(|h| std::str::from_utf8(h).ok()).ok_or(format!("% @ {i}"))?;
            out.push(u8::from_str_radix(h, 16).map_err(|e| e.to_string())?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|e| e.to_string())
}

/// Accepts standard and URL-safe alphabets, with or without padding and line breaks.
pub fn b64_decode(s: &str) -> Result<Vec<u8>, String> {
    let c: String = s.chars().filter(|c| !c.is_whitespace() && *c != '=').map(|c| match c { '+' => '-', '/' => '_', c => c }).collect();
    URL_SAFE_NO_PAD.decode(c).map_err(|e| e.to_string())
}

pub fn jwt(s: &str) -> Result<(String, String), String> {
    let p: Vec<&str> = s.trim().split('.').collect();
    if !(2..=3).contains(&p.len()) {
        return Err("header.payload.signature".into());
    }
    let part = |s| -> Result<String, String> {
        let v: serde_json::Value = serde_json::from_slice(&b64_decode(s)?).map_err(|e| e.to_string())?;
        serde_json::to_string_pretty(&v).map_err(|e| e.to_string())
    };
    Ok((part(p[0])?, part(p[1])?))
}

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    getrandom::fill(&mut b).expect("Windows provides random bytes");
    b
}

pub fn uuid(v7_ms: Option<u64>) -> String {
    let mut b: [u8; 16] = random();
    if let Some(ms) = v7_ms {
        b[..6].copy_from_slice(&ms.to_be_bytes()[2..]);
    }
    b[6] = (b[6] & 0x0f) | if v7_ms.is_some() { 0x70 } else { 0x40 };
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = hex(&b);
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
fn ulid(ms: u64) -> String {
    let r = random::<16>();
    (0..10).rev().map(|i| ms >> (5 * i) & 31).chain(r.iter().map(|b| u64::from(b & 31))).map(|i| CROCKFORD[i as usize] as char).collect()
}
/// The milliseconds inside a ULID.
fn ulid_time(id: &str) -> Option<i64> {
    let d: Vec<i64> = id.trim().bytes().map(|c| CROCKFORD.iter().position(|x| *x == c.to_ascii_uppercase()).map(|p| p as i64)).collect::<Option<_>>()?;
    (d.len() == 26).then(|| d[..10].iter().fold(0, |n, x| n * 32 + x))
}

/// Indents (or, with 0, minifies) without rewriting the values: big numbers and repeated keys stay as they were.
fn reindent(s: &str, by: usize) -> Result<String, serde_json::Error> {
    serde_json::from_str::<serde::de::IgnoredAny>(s)?;
    let b = s.as_bytes();
    let (mut out, mut depth, mut i) = (String::with_capacity(s.len()), 0, 0);
    let line = |out: &mut String, depth: usize| if by > 0 { out.push('\n'); out.extend(std::iter::repeat_n(' ', by * depth)) };
    while i < b.len() {
        let from = i;
        i += 1;
        match b[from] {
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            b'"' => {
                while b[i] != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
                out.push_str(&s[from..i]);
            }
            c @ (b'{' | b'[') => {
                out.push(c as char);
                while b[i].is_ascii_whitespace() {
                    i += 1;
                }
                if matches!(b[i], b'}' | b']') {
                    out.push(b[i] as char);
                    i += 1;
                } else {
                    depth += 1;
                    line(&mut out, depth);
                }
            }
            c @ (b'}' | b']') => {
                depth -= 1;
                line(&mut out, depth);
                out.push(c as char);
            }
            b',' => {
                out.push(',');
                line(&mut out, depth);
            }
            b':' => out.push_str(if by > 0 { ": " } else { ":" }),
            c => out.push(c as char), // digits and the letters of true, false and null
        }
    }
    Ok(out)
}

const LOREM: &str = "lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod tempor incididunt ut labore et dolore magna aliqua enim ad minim veniam quis nostrud exercitation ullamco laboris nisi aliquip ex ea commodo consequat duis aute irure in reprehenderit voluptate velit esse cillum fugiat nulla pariatur excepteur sint occaecat cupidatat non proident sunt culpa qui officia deserunt mollit anim id est laborum";
fn lorem(paragraphs: usize, sentences: usize) -> String {
    let words: Vec<&str> = LOREM.split(' ').collect();
    let sentence = |first: bool| {
        let mut w: Vec<&str> = (0..6 + below(10)).map(|_| words[below(words.len())]).collect();
        if first {
            w[..2].copy_from_slice(&words[..2]);
        }
        let s = w.join(" ");
        format!("{}{}.", s[..1].to_uppercase(), &s[1..])
    };
    (0..paragraphs).map(|p| (0..sentences).map(|i| sentence(p + i == 0)).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\n\n")
}

/// Bits if every character were random: length x log2 of the kinds used.
fn entropy(p: &str) -> f64 {
    let has = |f: fn(char) -> bool| p.chars().any(f);
    let n: u32 = [(has(|c| c.is_ascii_lowercase()), 26), (has(|c| c.is_ascii_uppercase()), 26), (has(|c| c.is_ascii_digit()), 10), (has(|c| !c.is_ascii_alphanumeric()), 33)].iter().filter(|x| x.0).map(|x| x.1).sum();
    if n == 0 { 0.0 } else { p.chars().count() as f64 * f64::from(n).log2() }
}

/// Read-only text that can be selected, with a copy button. The label names both.
pub fn copyable(ui: &mut Ui, t: &I18n, id: &str, text: &str) {
    if text.is_empty() {
        return;
    }
    let l = ui.horizontal(|ui| {
        let l = ui.label(RichText::new(id).size(12.0).color(P.muted));
        if dh_core::ui::small(ui, t.tx("Copiar", "Copy")).clicked() {
            ui.ctx().copy_text(text.to_string());
        }
        l.id
    }).inner;
    let mut view = text;
    ui.add(egui::TextEdit::multiline(&mut view).id_salt(id).font(theme::mono(12.5)).desired_width(f32::INFINITY).desired_rows(1).margin(10)).labelled_by(l);
}

/// Remembers the last result: `show` runs up to 60 times a second.
struct Memo<K, V>(Option<(K, V)>);
impl<K, V> Default for Memo<K, V> {
    fn default() -> Self {
        Self(None)
    }
}
impl<K: PartialEq, V> Memo<K, V> {
    fn get(&mut self, key: K, make: impl FnOnce(&K) -> V) -> &V {
        if self.0.as_ref().is_none_or(|x| x.0 != key) {
            let v = make(&key);
            self.0 = Some((key, v));
        }
        &self.0.as_ref().expect("just filled").1
    }
}

const TOOLS: [(&str, &[&str]); 3] = [("convert", &["unit", "color", "rule3"]), ("text", &["json", "encode", "hash", "diff", "regex", "lorem"]), ("dev", &["jwt", "cron", "ids", "password"])];

/// Pieces of the text (true: inside a match) and how many matches, up to the limit.
type Matches = Result<(Vec<(String, bool)>, Vec<String>, bool), String>;
type Diff = Vec<(similar::ChangeTag, String)>;

pub struct Page {
    tool: &'static str,
    // units
    cat: &'static str,
    units: (&'static str, &'static str),
    value: String,
    /// Text of each base, or of Unix and ISO: only the one being edited is the user's, the others follow.
    bases: [String; 4],
    time: [String; 2],
    millis: bool,
    three: [String; 3],
    inverse: bool,
    // colour
    hsv: [f64; 3],
    alpha: f64,
    typed: String,
    second: String,
    saved: Vec<String>,
    dropper: ui::Job<Result<Option<[u8; 3]>, ()>>,
    /// The list of recent colours is about to be cleared: waiting for the answer.
    forget: bool,
    note: Option<String>,
    // text
    input: String,
    json: Result<String, String>,
    encoding: &'static str,
    decode: bool,
    key: String,
    old: String,
    new: String,
    pattern: String,
    flags: [bool; 4],
    token: String,
    cron: String,
    ids: (&'static str, usize, String),
    ulid: String,
    len: usize,
    sets: [bool; 4],
    password: String,
    lorem: (usize, usize, String),
    hashed: Memo<(String, String), Vec<(&'static str, String)>>,
    diffed: Memo<(String, String), Diff>,
    matched: Memo<(String, String, [bool; 4]), Matches>,
    /// The minute is part of the key: "next runs" moves on with the clock.
    runs: Memo<(String, i64, bool), Result<(String, Vec<String>), String>>,
}

impl Default for Page {
    fn default() -> Self {
        let s = String::from;
        Self {
            tool: "unit", cat: "temperature", units: ("C", "F"), value: s("1"), bases: ["11111111", "377", "255", "FF"].map(s), time: [s("0"), s("1970-01-01T00:00:00.000Z")], millis: false, three: ["100", "50", "80"].map(s), inverse: false,
            hsv: [45.0, 0.13, 0.94], alpha: 1.0, typed: String::new(), second: s("#101010"), saved: vec![], dropper: ui::Job::default(), forget: false, note: None,
            input: String::new(), json: Ok(String::new()), encoding: "base64", decode: false, key: String::new(), old: String::new(), new: String::new(), pattern: String::new(), flags: [false; 4], token: String::new(), cron: s("*/15 9-18 * * 1-5"),
            ids: ("UUID v4", 5, String::new()), ulid: String::new(), len: 20, sets: [true; 4], password: String::new(), lorem: (3, 5, String::new()), hashed: Memo::default(), diffed: Memo::default(), matched: Memo::default(), runs: Memo::default(),
        }
    }
}

fn area(ui: &mut Ui, label: &str, s: &mut String, hint: &str, rows: usize) {
    let l = ui.label(RichText::new(label).size(12.0).color(P.muted));
    ui.add(egui::TextEdit::multiline(s).id_salt(label).hint_text(hint).font(theme::mono(12.5)).desired_rows(rows).desired_width(f32::INFINITY).margin(10)).labelled_by(l.id);
}
/// A short field with its label in front; true when the user changed it.
fn field(ui: &mut Ui, label: &str, s: &mut String, width: f32) -> bool {
    let l = ui.label(RichText::new(label).color(P.muted));
    ui.add(egui::TextEdit::singleline(s).id_salt(label).font(theme::mono(13.0)).desired_width(width).margin(8)).labelled_by(l.id).changed()
}

const MAX_MATCHES: usize = 5000;
fn find(pattern: &str, text: &str, flags: [bool; 4]) -> Matches {
    let on: String = "imsx".chars().zip(flags).filter(|x| x.1).map(|x| x.0).collect();
    let full = if on.is_empty() { pattern.to_string() } else { format!("(?{on}){pattern}") };
    // the limit stops patterns that would take forever
    let re = fancy_regex::RegexBuilder::new(&full).backtrack_limit(500_000).build().map_err(|e| e.to_string())?;
    let (mut parts, mut list, mut last) = (vec![], vec![], 0);
    for c in re.captures_iter(text) {
        let c = c.map_err(|e| e.to_string())?;
        if list.len() == MAX_MATCHES {
            parts.push((text[last..].to_string(), false));
            return Ok((parts, list, true));
        }
        let m = c.get(0).expect("the whole match");
        let groups: Vec<&str> = c.iter().skip(1).map(|g| g.map_or("--", |g| g.as_str())).collect();
        list.push(format!("{:>6}  {}   {}", m.start(), m.as_str(), groups.join(" | ")));
        if !m.as_str().is_empty() {
            parts.push((text[last..m.start()].to_string(), false));
            parts.push((m.as_str().to_string(), true));
            last = m.end();
        }
    }
    parts.push((text[last..].to_string(), false));
    Ok((parts, list, false))
}

fn diff(old: &str, new: &str) -> Diff {
    // past the deadline it is less minimal, never wrong
    let d = similar::TextDiff::configure().timeout(std::time::Duration::from_millis(400)).diff_lines(old, new);
    d.iter_all_changes().map(|c| (c.tag(), c.value().trim_end_matches(['\n', '\r']).to_string())).collect()
}

fn color32(c: Rgba) -> egui::Color32 {
    let [r, g, b, a] = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    egui::Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// A strip of colours to choose a value from 0 to 1 by dragging or with the arrow keys.
fn strip(ui: &mut Ui, label: &str, v: &mut f64, colors: &[egui::Color32]) {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width().min(320.0), 18.0), Sense::click_and_drag());
    drag(ui, &r, |p, k| *v = (p.map_or(*v, |p| p.x) + k.x * 0.01).clamp(0.0, 1.0));
    r.widget_info(|| egui::WidgetInfo::slider(true, *v, label));
    let mut m = egui::Mesh::default();
    for (i, c) in colors.iter().enumerate() {
        let x = egui::lerp(rect.x_range(), i as f32 / (colors.len() - 1) as f32);
        m.colored_vertex(egui::pos2(x, rect.top()), *c);
        m.colored_vertex(egui::pos2(x, rect.bottom()), *c);
        if i > 0 {
            let n = i as u32 * 2;
            m.add_triangle(n - 2, n - 1, n);
            m.add_triangle(n - 1, n, n + 1);
        }
    }
    ui.painter().add(m);
    mark(ui, egui::pos2(egui::lerp(rect.x_range(), *v as f32), rect.center().y), r.has_focus());
    r.on_hover_text(label);
}
fn mark(ui: &Ui, at: egui::Pos2, focus: bool) {
    ui.painter().circle_stroke(at, 8.0, egui::Stroke::new(3.0, egui::Color32::BLACK));
    ui.painter().circle_stroke(at, 8.0, egui::Stroke::new(if focus { 3.0 } else { 1.5 }, egui::Color32::WHITE));
}
/// Where in the widget the pointer is (0 to 1 on each side), and how much the arrow keys ask for.
fn drag(ui: &Ui, r: &egui::Response, set: impl FnOnce(Option<DVec>, DVec)) {
    if r.clicked() || r.drag_started() {
        r.request_focus();
    }
    let mut keys = DVec { x: 0.0, y: 0.0 };
    if r.has_focus() {
        // or the arrows would move the focus instead
        ui.memory_mut(|m| m.set_focus_lock_filter(r.id, egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() }));
        let n = |k| ui.input(|i| f64::from(i.num_presses(k) as u32));
        use egui::Key::{ArrowDown, ArrowLeft, ArrowRight, ArrowUp};
        keys = DVec { x: n(ArrowRight) - n(ArrowLeft), y: n(ArrowUp) - n(ArrowDown) };
    }
    let at = r.interact_pointer_pos().filter(|_| r.is_pointer_button_down_on() || r.clicked()).map(|p| (p - r.rect.min) / r.rect.size()).map(|v| DVec { x: v.x.into(), y: v.y.into() });
    set(at, keys);
}

#[derive(Clone, Copy)]
struct DVec {
    x: f64,
    y: f64,
}

/// How "1.500" was understood, since it can be two numbers.
fn read_as(ui: &mut Ui, t: &I18n, typed: &[(&str, &str)]) {
    let en = t.lang == dh_core::i18n::Lang::En;
    let v: Vec<String> = typed.iter().filter(|x| convert::ambiguous(x.1)).filter_map(|(name, s)| {
        let n = convert::number(convert::parse(s, en)?);
        Some(format!("{name}{}", if en { n } else { n.replace('.', ",") }))
    }).collect();
    if !v.is_empty() {
        ui::help(ui, &format!("{} {}", t.tx("Lido como", "Read as"), v.join("; ")));
    }
}

impl Page {
    fn unit(&mut self, ui: &mut Ui, t: &I18n) {
        ui.horizontal_wrapped(|ui| {
            for c in CATEGORIES {
                if dh_core::ui::pick(ui, self.cat == c.0, t.t(&format!("devx.cat.{}", c.0))).clicked() {
                    (self.cat, self.units) = (c.0, (c.1, c.2));
                }
            }
            for c in ["bases", "timestamp"] {
                dh_core::ui::choice(ui, &mut self.cat, c, t.t(&format!("devx.cat.{c}")));
            }
        });
        ui.add_space(6.0);
        let en = t.lang == dh_core::i18n::Lang::En;
        if self.cat == "bases" {
            for (i, (k, b)) in [("devx.bin", 2), ("devx.oct", 8), ("devx.dec", 10), ("devx.hex", 16)].into_iter().enumerate() {
                ui.horizontal(|ui| {
                    if field(ui, t.t(k), &mut self.bases[i], 420.0) {
                        for (j, to) in [2, 8, 10, 16].into_iter().enumerate().filter(|x| x.0 != i) {
                            self.bases[j] = convert::rebase(&self.bases[i], b, to).unwrap_or_default();
                        }
                    }
                    if !self.bases[i].is_empty() && convert::rebase(&self.bases[i], b, 10).is_none() {
                        ui.label(RichText::new(t.t("devx.invalidInput")).color(P.bad));
                    }
                });
            }
            return drop(ui::help(ui, t.t("devx.basesHelp")));
        }
        if self.cat == "timestamp" {
            return self.timestamp(ui, t);
        }
        let Some(c) = CATEGORIES.iter().find(|c| c.0 == self.cat) else { return };
        let v = convert::parse(&self.value, en);
        ui.horizontal_wrapped(|ui| {
            field(ui, t.t("devx.value"), &mut self.value, 160.0);
            let combo = |ui: &mut Ui, id: &'static str, u: &mut &'static str| {
                let name = |id: &str| c.3.iter().find(|x| x.0 == id).map(|x| convert::unit_name(t, c.0, x)).unwrap_or_default();
                let r = dh_core::ui::combo(id).width(190.0).selected_text(name(u)).show_ui(ui, |ui| for x in c.3 { dh_core::ui::choice(ui, u, x.0, convert::unit_name(t, c.0, x)); });
                crate::named(&r.response, id);
            };
            combo(ui, t.tx("De", "From"), &mut self.units.0);
            if ui::button(ui, t.t("devx.swap"), true).clicked() {
                std::mem::swap(&mut self.units.0, &mut self.units.1);
            }
            combo(ui, t.tx("Para", "To"), &mut self.units.1);
        });
        let shown = |n: f64| { let s = convert::number(n); if en { s } else { s.replace('.', ",") } };
        match v {
            Some(v) => {
                read_as(ui, t, &[("", &self.value)]);
                copyable(ui, t, t.t("devx.result"), &shown(convert::convert(self.cat, self.units.0, self.units.1, v)));
                let all: Vec<_> = c.3.iter().map(|u| (convert::unit_name(t, c.0, u), shown(convert::convert(self.cat, self.units.0, u.0, v)))).collect();
                ui::facts(ui, "units", &all);
            }
            None => ui::notice(ui, P.warn, t.t("devx.notNumber")),
        }
        match self.cat {
            "data" => _ = ui::help(ui, t.t("devx.dataHelp")),
            "datarate" => _ = ui::help(ui, t.t("devx.rateHelp")),
            _ => {}
        }
    }

    fn timestamp(&mut self, ui: &mut Ui, t: &I18n) {
        let scale = if self.millis { 1 } else { 1000 };
        let unix = |s: &str| s.trim().parse::<i64>().ok().and_then(|n| n.checked_mul(scale));
        ui.horizontal(|ui| {
            let was = unix(&self.time[0]);
            dh_core::ui::choice(ui, &mut self.millis, false, t.t("devx.seconds"));
            dh_core::ui::choice(ui, &mut self.millis, true, t.t("devx.milliseconds"));
            if dh_core::ui::small(ui, t.t("devx.now")).clicked() {
                let ms = chrono::Utc::now().timestamp_millis();
                self.time = [(ms / if self.millis { 1 } else { 1000 }).to_string(), convert::iso(ms).unwrap_or_default()];
            } else if let Some(ms) = was.filter(|_| self.millis != (scale == 1)) {
                self.time[0] = ms.div_euclid(if self.millis { 1 } else { 1000 }).to_string();
            }
        });
        let scale = if self.millis { 1 } else { 1000 };
        let unix = |s: &str| s.trim().parse::<i64>().ok().and_then(|n| n.checked_mul(scale));
        ui.horizontal(|ui| if field(ui, "Unix", &mut self.time[0], 220.0) {
            self.time[1] = unix(&self.time[0]).and_then(convert::iso).unwrap_or_default();
        });
        ui.horizontal(|ui| if field(ui, "ISO 8601 (UTC)", &mut self.time[1], 260.0) {
            self.time[0] = convert::from_iso(&self.time[1]).map(|ms| ms.div_euclid(scale).to_string()).unwrap_or_default();
        });
        match unix(&self.time[0]).and_then(convert::local) {
            Some(l) => copyable(ui, t, t.t("devx.local"), &l),
            None => ui::notice(ui, P.warn, t.t("devx.invalidInput")),
        }
        ui::help(ui, t.t("devx.tsHelp"));
    }

    fn rule3(&mut self, ui: &mut Ui, t: &I18n) {
        let en = t.lang == dh_core::i18n::Lang::En;
        ui.horizontal(|ui| {
            dh_core::ui::choice(ui, &mut self.inverse, false, t.t("devx.r3.direct"));
            dh_core::ui::choice(ui, &mut self.inverse, true, t.t("devx.r3.inverse"));
        });
        let [a, b, c] = &mut self.three;
        ui.horizontal(|ui| { field(ui, "A", a, 140.0); field(ui, "B", b, 140.0); });
        ui.horizontal(|ui| {
            field(ui, "C", c, 140.0);
            let n = [a, b, c].map(|s| convert::parse(s, en));
            let x = if let [Some(a), Some(b), Some(c)] = n { convert::rule_of_three(a, b, c, self.inverse) } else { None };
            let s = x.map_or("--".into(), convert::number);
            ui.label(RichText::new(format!("X = {}", if en { s } else { s.replace('.', ",") })).font(theme::mono(18.0)).color(P.strong));
        });
        read_as(ui, t, &[("A = ", &self.three[0]), ("B = ", &self.three[1]), ("C = ", &self.three[2])]);
        ui::help(ui, if self.inverse { "A x B = C x X" } else { t.tx("A está para B, assim como C está para X", "A is to B as C is to X") });
    }

    fn set_color(&mut self, c: Rgba) {
        let h = convert::hsv(c);
        // grey has no hue: keep the one on screen
        self.hsv = [if h[1] == 0.0 { self.hsv[0] } else { h[0] }, h[1], h[2]];
        self.alpha = c[3];
        self.typed.clear();
    }
    fn keep_color(&mut self) {
        let was = self.saved.clone();
        let h = convert::hex(convert::from_hsv(self.hsv, self.alpha));
        self.saved.retain(|x| *x != h);
        self.saved.insert(0, h);
        self.saved.truncate(24);
        self.write_colors(was);
    }
    /// What the screen shows is what is on the disk: `was` comes back when it cannot be written.
    fn write_colors(&mut self, was: Vec<String>) {
        self.note = settings::save("devtools-colors", &self.saved).err().map(|e| e.to_string());
        if self.note.is_some() {
            self.saved = was;
        }
    }

    fn color(&mut self, ui: &mut Ui, t: &I18n) {
        if let Some(r) = self.dropper.poll() {
            match r {
                Ok(Ok(Some(c))) => {
                    self.set_color([c[0], c[1], c[2], 255].map(|v| f64::from(v) / 255.0));
                    self.keep_color();
                }
                Ok(Ok(None)) => {} // cancelled
                Ok(Err(())) | Err(()) => self.note = Some(t.t("devx.eyeFail").into()),
            }
        }
        let c = convert::from_hsv(self.hsv, self.alpha);
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                let (rect, r) = ui.allocate_exact_size(vec2(320.0, 200.0), Sense::click_and_drag());
                let [_, s, v] = &mut self.hsv;
                drag(ui, &r, |p, k| {
                    *s = (p.map_or(*s, |p| p.x) + k.x * 0.01).clamp(0.0, 1.0);
                    *v = (p.map_or(*v, |p| 1.0 - p.y) + k.y * 0.01).clamp(0.0, 1.0);
                });
                let label = format!("{}: {:.0}%, {:.0}%", t.t("devx.svArea"), *s * 100.0, *v * 100.0);
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, &label));
                let quad = |c: [egui::Color32; 4]| { // left top, right top, left bottom, right bottom
                    let mut m = egui::Mesh::default();
                    for (p, c) in [rect.left_top(), rect.right_top(), rect.left_bottom(), rect.right_bottom()].into_iter().zip(c) {
                        m.colored_vertex(p, c);
                    }
                    m.add_triangle(0, 1, 2);
                    m.add_triangle(1, 2, 3);
                    m
                };
                let (hue, w, k, none) = (color32(convert::from_hsv([self.hsv[0], 1.0, 1.0], 1.0)), egui::Color32::WHITE, egui::Color32::BLACK, egui::Color32::TRANSPARENT);
                ui.painter().add(quad([w, hue, w, hue]));
                ui.painter().add(quad([none, none, k, k]));
                mark(ui, egui::pos2(egui::lerp(rect.x_range(), self.hsv[1] as f32), egui::lerp(rect.y_range(), 1.0 - self.hsv[2] as f32)), r.has_focus());
                let mut h = self.hsv[0] / 360.0;
                strip(ui, t.t("devx.hue"), &mut h, &[0, 60, 120, 180, 240, 300, 360].map(|h| color32(convert::from_hsv([f64::from(h), 1.0, 1.0], 1.0))));
                self.hsv[0] = (h * 360.0).min(359.99);
                strip(ui, t.t("devx.alpha"), &mut self.alpha, &[color32([c[0], c[1], c[2], 0.0]), color32([c[0], c[1], c[2], 1.0])]);
            });
            ui.vertical(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(200.0, 48.0), Sense::hover());
                ui.painter().rect(rect, 8.0, color32(c), egui::Stroke::new(1.0, P.line_strong), egui::StrokeKind::Inside);
                ui.horizontal(|ui| {
                    if ui::button(ui, t.t("devx.save"), true).clicked() {
                        self.keep_color();
                    }
                    if ui::button(ui, t.tx("Conta-gotas", "Eyedropper"), !self.dropper.running()).on_hover_text(t.t("devx.eyedropper")).clicked() {
                        self.note = None;
                        self.dropper.start(ui.ctx(), crate::overlay::color);
                    }
                });
                ui.horizontal(|ui| if field(ui, t.tx("Colar uma cor", "Paste a color"), &mut self.typed, 200.0) && let Some(c) = convert::color(&self.typed) {
                    let typed = std::mem::take(&mut self.typed);
                    self.set_color(c);
                    self.typed = typed;
                });
                if !self.typed.trim().is_empty() && convert::color(&self.typed).is_none() {
                    ui.label(RichText::new(t.t("devx.invalidColor")).color(P.bad));
                }
                for (name, v) in convert::written(c) {
                    ui.horizontal(|ui| {
                        if dh_core::ui::small(ui, t.t("devx.copy")).clicked() {
                            ui.ctx().copy_text(v.clone());
                        }
                        ui.label(RichText::new(name).color(P.muted));
                        ui.label(RichText::new(v).font(theme::mono(13.0)));
                    });
                }
            });
        });
        if let Some(n) = &self.note {
            ui::notice(ui, P.bad, n);
        }
        ui::section(ui, t.t("devx.contrast"));
        ui.horizontal(|ui| field(ui, t.t("devx.secondColor"), &mut self.second, 120.0));
        let second = convert::color(&self.second).map(|c| [c[0], c[1], c[2], 1.0]);
        for (name, over) in [("devx.onWhite", Some([1.0; 4])), ("devx.onBlack", Some([0.0, 0.0, 0.0, 1.0])), ("devx.onCustom", second)] {
            ui.horizontal(|ui| {
                let Some(over) = over else {
                    ui.label(t.t("devx.invalidColor"));
                    return;
                };
                let r = convert::contrast(c, over);
                egui::Frame::new().fill(color32(over)).inner_margin(8).corner_radius(6).show(ui, |ui| ui.label(RichText::new(t.t("devx.sample")).color(color32(c))));
                ui.label(RichText::new(t.t(name)).color(P.muted));
                ui.label(RichText::new(format!("{}:1", t.num((r * 100.0).floor() / 100.0, 2))).font(theme::mono(13.0)));
                for (what, min) in [("AA", 4.5), ("AAA", 7.0)] {
                    let (ok, big) = (r >= min, r >= if min < 5.0 { 3.0 } else { 4.5 });
                    let s = if ok { what.to_string() } else if big { format!("{what} ({})", t.t("devx.large")) } else { format!("{what}: {}", t.tx("não", "no")) };
                    ui.label(RichText::new(s).color(if ok { P.ok } else if big { P.warn } else { P.bad }));
                }
            });
        }
        if self.alpha < 1.0 {
            ui::help(ui, t.t("devx.alphaNote"));
        }
        ui::section(ui, t.t("devx.history"));
        if self.saved.is_empty() {
            return drop(ui::help(ui, t.t("devx.historyEmpty")));
        }
        let mut pick = None;
        ui.horizontal_wrapped(|ui| {
            for h in &self.saved {
                let Some(c) = convert::color(h) else { continue };
                if ui.add(egui::Button::new(RichText::new(h).font(theme::mono(11.0)).color(if convert::contrast(c, [0.0, 0.0, 0.0, 1.0]) > 6.0 { egui::Color32::BLACK } else { egui::Color32::WHITE })).fill(color32(c))).clicked() {
                    pick = Some(c);
                }
            }
            if dh_core::ui::small(ui, t.t("devx.clear")).clicked() {
                self.forget = true;
            }
        });
        if let Some(c) = pick {
            self.set_color(c);
        }
        if self.forget {
            if let Some(yes) = ui::confirm(ui.ctx(), t, "colors-clear", t.tx("Limpar as cores recentes?", "Clear the recent colours?"), t.tx("A lista não pode ser recuperada.", "The list cannot be recovered."), t.t("devx.clear")) {
                self.forget = false;
                if yes {
                    let was = std::mem::take(&mut self.saved);
                    self.write_colors(was);
                }
            }
        }
    }

    fn encode(&mut self, ui: &mut Ui, t: &I18n) {
        ui.horizontal(|ui| {
            for (id, name) in [("base64", "Base64"), ("url", "URL"), ("html", "HTML")] {
                dh_core::ui::choice(ui, &mut self.encoding, id, name);
            }
            ui.separator();
            dh_core::ui::choice(ui, &mut self.decode, false, t.t("devx.encode"));
            dh_core::ui::choice(ui, &mut self.decode, true, t.t("devx.decode"));
        });
        area(ui, t.t("devx.input"), &mut self.input, "", 6);
        // shortcut: runs on every frame; fine for what fits in a text box
        match transform(self.encoding, &self.input, !self.decode, "") {
            Ok(s) => {
                copyable(ui, t, t.t("devx.output"), &s);
                if !s.is_empty() && ui::button(ui, t.t("devx.useAsInput"), true).clicked() {
                    self.input = s;
                    self.decode = !self.decode;
                }
            }
            Err(_) => ui::notice(ui, P.bad, t.t("devx.invalidInput")),
        }
    }

    fn json(&mut self, ui: &mut Ui, t: &I18n) {
        area(ui, t.t("devx.json.in"), &mut self.input, t.t("devx.json.ph"), 10);
        ui.horizontal(|ui| {
            for (i, k) in ["devx.json.format", "devx.json.minify"].into_iter().enumerate() {
                if (if i == 0 { ui::primary } else { ui::button })(ui, t.t(k), !self.input.trim().is_empty()).clicked() {
                    self.json = reindent(&self.input, if i == 0 { 2 } else { 0 }).map_err(|e| e.to_string());
                }
            }
        });
        match &self.json {
            Ok(s) => copyable(ui, t, t.t("devx.json.out"), s),
            Err(e) => ui::notice(ui, P.bad, e),
        }
    }

    fn hash(&mut self, ui: &mut Ui, t: &I18n) {
        area(ui, t.t("devx.hash.in"), &mut self.input, t.t("devx.hash.placeholder"), 5);
        ui.horizontal(|ui| field(ui, t.tx("Chave HMAC (opcional)", "HMAC key (optional)"), &mut self.key, 260.0));
        for (n, v) in self.hashed.get((self.input.clone(), self.key.clone()), |(s, k)| hashes(s.as_bytes(), k.as_bytes())) {
            copyable(ui, t, n, v);
        }
    }

    fn diff(&mut self, ui: &mut Ui, t: &I18n) {
        ui.columns(2, |c| {
            area(&mut c[0], t.t("devx.diff.old"), &mut self.old, t.t("devx.diff.oldPh"), 10);
            area(&mut c[1], t.t("devx.diff.new"), &mut self.new, t.t("devx.diff.newPh"), 10);
        });
        if self.old.is_empty() && self.new.is_empty() {
            return drop(ui::help(ui, t.t("devx.diff.empty")));
        }
        use similar::ChangeTag::{Delete, Equal, Insert};
        let d = self.diffed.get((self.old.clone(), self.new.clone()), |(a, b)| diff(a, b));
        let n = |k| d.iter().filter(|x| x.0 == k).count();
        if n(Equal) == d.len() {
            return ui::notice(ui, P.ok, t.t("devx.diff.none"));
        }
        ui::help(ui, &format!("+{} -{}", n(Insert), n(Delete)));
        egui::ScrollArea::both().id_salt("diff").max_height(360.0).show_rows(ui, 17.0, d.len(), |ui, rows| {
            for (k, s) in &d[rows] {
                let (sign, color) = match k { Insert => ("+", P.ok), Delete => ("-", P.bad), Equal => (" ", P.muted) };
                ui.add(egui::Label::new(RichText::new(format!("{sign} {s}")).font(theme::mono(12.5)).color(color)).extend());
            }
        });
    }

    fn regex(&mut self, ui: &mut Ui, t: &I18n) {
        ui.horizontal(|ui| field(ui, t.t("devx.pattern"), &mut self.pattern, 480.0));
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(t.t("devx.flags")).color(P.muted));
            for (on, (f, help)) in self.flags.iter_mut().zip([("i", t.tx("ignorar maiúsculas", "ignore case")), ("m", t.tx("^ e $ em cada linha", "^ and $ on each line")), ("s", t.tx(". inclui quebras de linha", ". includes line breaks")), ("x", t.tx("ignorar espaços no padrão", "ignore spaces in the pattern"))]) {
                dh_core::ui::check(ui, on, format!("{f}: {help}"));
            }
        });
        area(ui, t.t("devx.testText"), &mut self.input, "", 7);
        if self.pattern.is_empty() {
            return;
        }
        match self.matched.get((self.pattern.clone(), self.input.clone(), self.flags), |(p, s, f)| find(p, s, *f)) {
            Err(e) => ui::notice(ui, P.bad, e),
            Ok((parts, list, more)) => {
                ui::help(ui, &format!("{}: {}{}", t.t("devx.matches"), list.len(), if *more { "+" } else { "" }));
                let mut job = egui::text::LayoutJob::default();
                job.wrap.max_width = ui.available_width();
                for (s, hit) in parts {
                    let mut f = egui::TextFormat::simple(theme::mono(12.5), if *hit { P.ink } else { P.soft });
                    if *hit {
                        f.background = P.corona;
                    }
                    job.append(s, 0.0, f);
                }
                egui::ScrollArea::vertical().id_salt("marked").max_height(200.0).show(ui, |ui| ui.label(job));
                egui::ScrollArea::both().id_salt("list").max_height(200.0).show_rows(ui, 17.0, list.len(), |ui, rows| for l in &list[rows] {
                    ui.add(egui::Label::new(RichText::new(l).font(theme::mono(12.0))).extend());
                });
            }
        }
    }

    fn jwt(&mut self, ui: &mut Ui, t: &I18n) {
        area(ui, t.t("devx.jwtToken"), &mut self.token, "eyJhbGciOi...", 4);
        if self.token.trim().is_empty() {
            return;
        }
        match jwt(&self.token) {
            Ok((h, p)) => {
                copyable(ui, t, "Header", &h);
                copyable(ui, t, "Payload", &p);
                let v: serde_json::Value = serde_json::from_str(&p).unwrap_or_default();
                let when = |k: &str| v[k].as_f64().map(|s| s * 1000.0).filter(|ms| ms.abs() < 8.64e15).map(|ms| ms as i64).and_then(|ms| Some((ms, convert::local(ms)?)));
                if let Some((_, s)) = when("iat") {
                    ui::help(ui, &format!("{}: {s}", t.t("devx.issuedAt")));
                }
                if let Some((ms, s)) = when("exp") {
                    let gone = ms < chrono::Utc::now().timestamp_millis();
                    ui::notice(ui, if gone { P.warn } else { P.ok }, &format!("{}: {s}", t.t(if gone { "devx.expired" } else { "devx.expiresAt" })));
                }
                ui::help(ui, t.t("devx.jwtNoVerify"));
            }
            Err(e) => ui::notice(ui, P.bad, &format!("{}: {e}", t.t("devx.invalidJwt"))),
        }
    }

    fn cron(&mut self, ui: &mut Ui, t: &I18n) {
        ui.horizontal(|ui| field(ui, t.t("devx.cronExpr"), &mut self.cron, 240.0));
        let now = chrono::Local::now().naive_local();
        let r = self.runs.get((self.cron.clone(), now.and_utc().timestamp() / 60, t.lang == dh_core::i18n::Lang::En), |(s, ..)| {
            let c = convert::Cron::parse(s, t)?;
            Ok((c.explain(t), c.next(now, 5).iter().map(|d| d.format("%Y-%m-%d %H:%M").to_string()).collect()))
        });
        match r {
            Ok((s, next)) => {
                ui.label(RichText::new(s).size(15.0).color(P.strong));
                if next.is_empty() {
                    ui::notice(ui, P.warn, t.tx("Nenhuma execução nos próximos 30 anos: essa data não existe.", "No run in the next 30 years: that date does not exist."));
                } else {
                    copyable(ui, t, t.t("devx.nextRuns"), &next.join("\n"));
                }
            }
            Err(e) => ui::notice(ui, P.bad, e),
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(30));
    }

    fn make_ids(&mut self, ui: &mut Ui, t: &I18n) {
        ui.horizontal(|ui| {
            for k in ["UUID v4", "UUID v7", "ULID"] {
                dh_core::ui::choice(ui, &mut self.ids.0, k, k);
            }
            let l = ui.label(t.t("devx.quantity"));
            ui.add(egui::DragValue::new(&mut self.ids.1).range(1..=1000)).labelled_by(l.id);
            if ui::primary(ui, t.t("devx.generate"), true).clicked() {
                let ms = chrono::Utc::now().timestamp_millis() as u64;
                self.ids.2 = (0..self.ids.1).map(|_| match self.ids.0 { "ULID" => ulid(ms), "UUID v7" => uuid(Some(ms)), _ => uuid(None) }).collect::<Vec<_>>().join("\n");
            }
        });
        egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| copyable(ui, t, t.t("devx.result"), &self.ids.2));
        ui.horizontal(|ui| {
            field(ui, t.t("devx.ulidDate"), &mut self.ulid, 260.0);
            if !self.ulid.trim().is_empty() {
                let s = ulid_time(&self.ulid).and_then(convert::local);
                ui.label(RichText::new(s.as_deref().unwrap_or(t.t("devx.invalidUlid"))).color(if s.is_some() { P.text } else { P.bad }));
            }
        });
    }

    fn make_password(&mut self, ui: &mut Ui, t: &I18n) {
        ui.horizontal(|ui| {
            ui.add(egui::Slider::new(&mut self.len, 8..=64).text(t.t("devx.length")));
            for (on, n) in self.sets.iter_mut().zip(["a-z", "A-Z", "0-9", "!@#"]) {
                dh_core::ui::check(ui, on, n);
            }
            if ui::primary(ui, t.t("devx.genPassword"), self.sets.contains(&true)).clicked() {
                self.password = crate::vault::generate(self.len, self.sets).to_string();
            }
        });
        ui.horizontal(|ui| {
            field(ui, t.t("devx.checkStrength"), &mut self.password, 420.0);
            if !self.password.is_empty() && dh_core::ui::small(ui, t.t("devx.copy")).clicked() {
                ui.ctx().copy_text(self.password.clone());
            }
        });
        if !self.password.is_empty() {
            let bits = entropy(&self.password);
            let (k, c) = match bits { ..28.0 => ("veryWeak", P.bad), ..40.0 => ("weak", P.bad), ..60.0 => ("fair", P.warn), ..80.0 => ("strong", P.ok), _ => ("veryStrong", P.ok) };
            ui.horizontal(|ui| {
                ui::bar(ui, (bits / 128.0).min(1.0) as f32, c, 260.0);
                ui.label(RichText::new(format!("{} ({} bits)", t.t(&format!("devx.{k}")), t.num(bits, 0))).color(c));
            });
        }
        ui::help(ui, t.t("devx.pwLocal"));
        ui::help(ui, t.t("devx.entropyNote"));
    }

    fn make_lorem(&mut self, ui: &mut Ui, t: &I18n) {
        ui.horizontal(|ui| {
            let l = ui.label(t.t("devx.paragraphs"));
            ui.add(egui::DragValue::new(&mut self.lorem.0).range(1..=100)).labelled_by(l.id);
            let l = ui.label(t.t("devx.sentences"));
            ui.add(egui::DragValue::new(&mut self.lorem.1).range(1..=20)).labelled_by(l.id);
            if ui::primary(ui, t.t("devx.generate"), true).clicked() {
                self.lorem.2 = lorem(self.lorem.0, self.lorem.1);
            }
        });
        egui::ScrollArea::vertical().max_height(480.0).show(ui, |ui| copyable(ui, t, t.t("devx.result"), &self.lorem.2));
    }
}

impl dh_core::Page for Page {
    fn start(&mut self, _: &egui::Context) {
        self.saved = settings::load::<Vec<String>>("devtools-colors");
        self.saved.retain(|h| convert::color(h).is_some());
    }
    fn open_tab(&mut self, t: &str) {
        self.tool = TOOLS.iter().flat_map(|g| g.1).find(|x| **x == t).unwrap_or(&self.tool);
    }
    fn hidden(&mut self, _: &mut Cx) {
        self.password.clear();
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        ui::title(ui, t.t("devx.title"), t.tx("Tudo roda neste PC: nada do que você cola aqui é enviado.", "Everything runs on this PC: nothing you paste here is sent anywhere."));
        for (group, tools) in TOOLS {
            ui.horizontal_wrapped(|ui| {
                ui.allocate_ui_with_layout(egui::vec2(100.0, 28.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_min_width(100.0);
                    ui.label(RichText::new(t.t(&format!("devx.group.{group}"))).size(12.0).color(P.muted));
                });
                for id in tools {
                    dh_core::ui::choice(ui, &mut self.tool, id, t.t(&format!("devx.tool.{id}")));
                }
            });
        }
        ui.add_space(6.0);
        ui::card(ui, |ui| match self.tool {
            "color" => self.color(ui, t),
            "rule3" => self.rule3(ui, t),
            "json" => self.json(ui, t),
            "encode" => self.encode(ui, t),
            "hash" => self.hash(ui, t),
            "diff" => self.diff(ui, t),
            "regex" => self.regex(ui, t),
            "jwt" => self.jwt(ui, t),
            "cron" => self.cron(ui, t),
            "ids" => self.make_ids(ui, t),
            "password" => self.make_password(ui, t),
            "lorem" => self.make_lorem(ui, t),
            _ => self.unit(ui, t),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trips() {
        assert_eq!(url_decode(&url_encode("a b/ção?")).unwrap(), "a b/ção?");
        assert!(url_decode("%zz").is_err() && url_decode("%2").is_err() && url_decode("%é").is_err());
        assert_eq!(b64_decode("aGk_\naGk/").unwrap(), b64_decode("aGk/aGk_").unwrap());
        assert_eq!(jwt("eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.x").unwrap().1, "{\n  \"sub\": \"1\"\n}");
        assert!(jwt("eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0").is_ok() && jwt("a.b").is_err());
    }
    #[test]
    fn json_is_moved_not_rewritten() {
        let s = r#" {"z":12345678901234567890123,"a":1.10, "a":[ ],"é\"{,":[true,{"b":null} ]}"#;
        let min = r#"{"z":12345678901234567890123,"a":1.10,"a":[],"é\"{,":[true,{"b":null}]}"#;
        assert_eq!(reindent(s, 0).unwrap(), min);
        let p = reindent(s, 2).unwrap();
        assert!(p.starts_with("{\n  \"z\": 12345678901234567890123,\n") && p.ends_with("    {\n      \"b\": null\n    }\n  ]\n}"), "{p}");
        assert_eq!(reindent(&p, 0).unwrap(), min);
        assert!(reindent("{\"a\":}", 2).is_err() && reindent("", 2).is_err() && reindent(&"[".repeat(100_000), 2).is_err());
    }
    #[test]
    fn ids() {
        assert_eq!(&uuid(None)[14..15], "4");
        assert!(uuid(Some(1)).starts_with("00000000-0001-7"));
        let u = ulid(1_469_918_176_385);
        assert!(u.len() == 26 && u.starts_with("01ARYZ6S41") && ulid_time(&u) == Some(1_469_918_176_385)); // the example of the specification
        assert_eq!((ulid_time("01ARYZ6S4"), ulid_time(&"U".repeat(26))), (None, None));
    }
    #[test]
    fn regex_marks_what_it_finds() {
        let (parts, list, more) = find(r"(?<=@)(\w+)", "a@bc é@d", [false; 4]).unwrap();
        assert_eq!((parts.iter().filter(|p| p.1).map(|p| p.0.as_str()).collect::<Vec<_>>(), list.len(), more), (vec!["bc", "d"], 2, false));
        assert_eq!(parts.iter().map(|p| p.0.as_str()).collect::<String>(), "a@bc é@d");
        assert_eq!(find("A", "aA", [true, false, false, false]).unwrap().1.len(), 2);
        assert!(find("(", "a", [false; 4]).is_err());
        assert_eq!(find("", &"a".repeat(6000), [false; 4]).unwrap().1.len(), MAX_MATCHES);
        // a pattern that explodes gives an error, not a frozen window
        assert!(find(r"(a+)+(?=\1b)$", &"a".repeat(60), [false; 4]).is_err());
    }
    #[test]
    fn text_tools() {
        use similar::ChangeTag::{Delete, Equal, Insert};
        assert_eq!(diff("a\nb\nc", "a\nx\nc\r\n").iter().map(|x| (x.0, x.1.as_str())).collect::<Vec<_>>()[..3], [(Equal, "a"), (Delete, "b"), (Delete, "c")]);
        assert!(diff("a\nb", "a\nc\n").iter().any(|x| x.0 == Insert));
        let l = lorem(2, 3);
        assert!(l.starts_with("Lorem ipsum ") && l.split("\n\n").count() == 2 && l.matches('.').count() == 6);
        assert!((entropy("aA1!") - 4.0 * 95f64.log2()).abs() < 1e-9 && entropy("") == 0.0);
    }

    /// Every tool, with its example values, draws in both languages.
    #[test]
    fn every_tool_draws() {
        use dh_core::i18n::Lang;
        let sensors = dh_core::sensors::Sensors::start(|| {});
        for lang in [Lang::Pt, Lang::En] {
            for (id, cat) in TOOLS.iter().flat_map(|g| g.1).map(|id| (id, "area")).chain([(&"unit", "bases"), (&"unit", "timestamp")]) {
                let mut p = Page { cat, units: ("m2", "ha"), input: "a@b".into(), old: "a".into(), new: "b".into(), pattern: "@".into(), token: "eyJhbGciOiJIUzI1NiJ9.eyJleHAiOjF9.x".into(), saved: vec!["#FFFFFF80".into()], alpha: 0.5, password: "abc".into(), ..Default::default() };
                dh_core::Page::open_tab(&mut p, id);
                assert_eq!(p.tool, *id);
                let (t, sensors) = (dh_core::i18n::I18n::new(lang), &sensors);
                let mut h = egui_kittest::Harness::builder().with_size(vec2(1100.0, 900.0)).build_ui(move |ui| {
                    if ui.ctx().cumulative_frame_nr() == 0 {
                        egui_extras::install_image_loaders(ui.ctx());
                        theme::install(ui.ctx());
                    }
                    dh_core::Page::show(&mut p, ui, &mut Cx { t: &t, sensors, go: &mut None });
                });
                h.run_steps(3);
            }
        }
    }
}
