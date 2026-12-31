use crate::ciphers::{hashes, transform};
use crate::convert::{self, CATEGORIES, Rgba};
use crate::vault::below;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::{Cx, motion, settings, ui};
use eframe::egui::{self, RichText, Sense, Ui, vec2};
use zeroize::Zeroize;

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

/// Where the mistake is and what it is: serde only says it in English.
fn json_mistake(t: &I18n, e: &str) -> String {
    let Some((what, (line, column))) = e.rsplit_once(" at line ").and_then(|(w, at)| Some((w, at.split_once(" column ")?))) else { return e.into() };
    let known = [
        ("expected value", "falta um valor, ou sobra uma vírgula"),
        ("EOF", "o texto acaba antes de fechar"),
        ("expected `,`", "falta uma vírgula, ou fechar"),
        ("expected `:`", "faltam os dois-pontos"),
        ("key must be a string", "falta um nome entre aspas duplas, ou sobra uma vírgula"),
        ("trailing characters", "há texto depois do fim"),
    ];
    let pt = known.iter().find(|k| what.starts_with(k.0)).map_or(what, |k| k.1);
    format!("{} {line}, {} {column}: {}", t.tx("Linha", "Line"), t.tx("coluna", "column"), if t.lang == dh_core::i18n::Lang::Pt { pt } else { what })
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
                // each level makes every line inside it longer: a few thousand would take all the memory
                if by > 0 && depth == 500 {
                    return Err(serde::de::Error::custom("more than 500 levels"));
                }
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

/// The squares of a QR code with its margin, one point each: what is drawn, copied and saved is made out of it. None: too much text.
fn qr(text: &str) -> Option<egui::ColorImage> {
    use qrcode::{Color, EcLevel, QrCode};
    // half of the redundancy goes before the text is refused
    let q = QrCode::new(text).or_else(|_| QrCode::with_error_correction_level(text, EcLevel::L)).ok()?;
    let (n, dots) = (q.width(), q.to_colors());
    let side = n + 8; // readers want four squares of margin
    let dark = |x: usize, y: usize| (4..n + 4).contains(&x) && (4..n + 4).contains(&y) && dots[(y - 4) * n + x - 4] == Color::Dark;
    Some(egui::ColorImage::new([side, side], (0..side * side).map(|i| if dark(i % side, i / side) { egui::Color32::BLACK } else { egui::Color32::WHITE }).collect()))
}
/// The same with every square as many points wide as it takes to be a good picture.
fn enlarged(q: &egui::ColorImage) -> egui::ColorImage {
    let (side, by) = (q.resolution()[0], 1024usize.div_ceil(q.resolution()[0]));
    egui::ColorImage::new([side * by; 2], (0..side * by * side * by).map(|i| q.pixels()[i / (side * by) / by * side + i % (side * by) / by]).collect())
}
fn save_qr(q: &egui::ColorImage, to: &std::path::Path) -> Result<(), String> {
    let grey: Vec<u8> = q.pixels().iter().map(|p| p.r()).collect();
    image::save_buffer_with_format(to, &grey, q.resolution()[0] as u32, q.resolution()[1] as u32, image::ColorType::L8, image::ImageFormat::Png).map_err(|e| e.to_string())
}

/// Bits if every character were random: length x log2 of the kinds used. What repeats or only counts up does not add to the length.
fn entropy(p: &str) -> f64 {
    let has = |f: fn(char) -> bool| p.chars().any(f);
    let n: u32 = [(has(|c| c.is_ascii_lowercase()), 26), (has(|c| c.is_ascii_uppercase()), 26), (has(|c| c.is_ascii_digit()), 10), (has(|c| !c.is_ascii_alphanumeric()), 33)].iter().filter(|x| x.0).map(|x| x.1).sum();
    if n == 0 { 0.0 } else { crate::vault::telling(p) as f64 * f64::from(n).log2() }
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

/// Id, icon and what it is for, by group.
type Tool = (&'static str, &'static str, (&'static str, &'static str));
const TOOLS: [(&str, &[Tool]); 3] = [
    ("convert", &[
        ("unit", "Scale", ("Peso, distância, dados e mais", "Weight, distance, data and more")),
        ("color", "Palette", ("Escolher, copiar e ver contraste", "Pick, copy and check contrast")),
        ("timestamp", "Calendar", ("Data em número e de volta", "Dates to numbers and back")),
        ("bases", "Calculator", ("Binário, decimal e hexadecimal", "Binary, decimal and hexadecimal")),
        ("rule3", "Sliders", ("Se A vale B, quanto vale C?", "If A is B, how much is C?")),
    ]),
    ("text", &[
        ("json", "Brackets", ("Arruma, confere e compacta", "Tidies, checks and minifies")),
        ("encode", "Code", ("Codifica e decodifica", "Encodes and decodes")),
        ("hash", "Hash", ("MD5, SHA-256, HMAC e outros", "MD5, SHA-256, HMAC and others")),
        ("diff", "FileDiff", ("O que mudou entre dois textos", "What changed between two texts")),
        ("regex", "Search", ("Testa a expressão enquanto digita", "Tries the pattern as you type")),
        ("lorem", "Type", ("Texto para preencher espaço", "Text to fill space")),
        ("qr", "QrCode", ("Link ou texto para o celular ler", "A link or text to read with a phone")),
    ]),
    ("dev", &[
        ("jwt", "Key", ("O que há dentro do token", "What is inside the token")),
        ("cron", "Clock", ("Explica e mostra as próximas vezes", "Explains and shows the next times")),
        ("ids", "Fingerprint", ("Gera identificadores únicos", "Makes unique identifiers")),
        ("password", "Lock", ("Gera senhas e mede a força", "Makes passwords and rates them")),
    ]),
];
fn tools() -> impl Iterator<Item = &'static Tool> {
    TOOLS.iter().flat_map(|g| g.1)
}
fn tool_name(t: &I18n, id: &str) -> String {
    match id {
        "bases" => t.t("devx.cat.bases").into(),
        "timestamp" => t.tx("Data e timestamp", "Date and timestamp").into(),
        "qr" => "QR Code".into(),
        _ => t.t(&format!("devx.tool.{id}")).into(),
    }
}
fn unit_icon(cat: &str) -> &'static str {
    match cat {
        "temperature" => "Thermometer",
        "data" => "HardDrive",
        "datarate" => "Network",
        "length" => "ArrowRightLeft",
        "mass" => "Scale",
        "time" => "Clock",
        "speed" => "Gauge",
        "area" => "Square",
        "volume" => "Package",
        "energy" => "Zap",
        "pressure" => "Layers",
        "angle" => "RotateCcw",
        _ => "Activity",
    }
}

/// What a pasted text obviously is: the tool, and for `encode` which code. None when it could be anything.
fn guess(text: &str, t: &I18n) -> Option<(&'static str, &'static str)> {
    let s = text.trim();
    let word = !s.is_empty() && !s.contains(char::is_whitespace);
    let hex = |s: &str| s.bytes().all(|b| b.is_ascii_hexdigit());
    if s.is_empty() {
        None
    } else if word && jwt(s).is_ok() {
        Some(("jwt", ""))
    } else if s.starts_with(['{', '[']) && reindent(s, 0).is_ok() || s.starts_with('{') && s.contains("\":") {
        Some(("json", "")) // broken too: the tool says where
    } else if s.contains(['#', '(']) && convert::color(s).is_some() {
        Some(("color", ""))
    } else if s.starts_with('@') && s.len() > 1 && convert::Cron::parse(s, t).is_ok() || s.contains('*') && convert::Cron::parse(s, t).is_ok() {
        Some(("cron", ""))
    } else if word && [10, 13].contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit()) || s.len() >= 10 && s.as_bytes()[4] == b'-' && convert::from_iso(s).is_some() {
        Some(("timestamp", ""))
    } else if s.len() > 2 && ["0x", "0X"].iter().any(|p| s.strip_prefix(p).is_some_and(hex)) || s.len() > 2 && s.strip_prefix("0b").is_some_and(|r| r.bytes().all(|b| b"01".contains(&b))) {
        Some(("bases", ""))
    } else if word && s.contains(|c: char| c.is_ascii_digit()) && s.contains(|c: char| c.is_ascii_alphabetic()) && ulid_time(s).is_some() {
        Some(("ids", ""))
    } else if word && s.as_bytes().windows(3).any(|w| w[0] == b'%' && hex(&String::from_utf8_lossy(&w[1..]))) && url_decode(s).is_ok() {
        Some(("encode", "url"))
    } else if s.contains('&') && transform("html", s, false, "").is_ok_and(|x| x != s) {
        Some(("encode", "html"))
    } else {
        // what comes out has to be text: otherwise any word would do
        let text = |b: Vec<u8>| String::from_utf8(b).is_ok_and(|x| x.chars().count() > 3 && !x.chars().any(|c| c.is_control() && !c.is_whitespace()));
        (word && s.len() >= 8 && s.len() % 4 == 0 && !hex(s) && b64_decode(s).is_ok_and(text)).then_some(("encode", "base64"))
    }
}

/// Pieces of the text (true: inside a match) and how many matches, up to the limit.
type Matches = Result<(Vec<(String, bool)>, Vec<String>, bool), String>;
type Diff = Vec<(similar::ChangeTag, String)>;

pub struct Page {
    /// Empty: all of them, and the place to paste.
    tool: &'static str,
    paste: String,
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
    compact: bool,
    encoding: &'static str,
    decode: bool,
    key: String,
    old: String,
    new: String,
    pattern: String,
    flags: [bool; 4],
    token: String,
    /// Goes up when the page is left: a field with a secret is a new one afterwards, without what Ctrl+Z remembers of the old.
    visit: u32,
    qr: Memo<String, Option<(egui::ColorImage, egui::TextureHandle)>>,
    qr_file: ui::Ask<Result<std::path::PathBuf, String>>,
    qr_said: Option<Result<std::path::PathBuf, String>>,
    cron: String,
    ids: (&'static str, usize, String),
    ulid: String,
    len: usize,
    sets: [bool; 4],
    password: String,
    /// What copies a secret.
    copy: fn(&str) -> bool,
    lorem: (usize, usize, String),
    tidy: Memo<(String, bool), Result<String, String>>,
    hashed: Memo<(String, String), Vec<(&'static str, String)>>,
    diffed: Memo<(String, String), Diff>,
    matched: Memo<(String, String, [bool; 4]), Matches>,
    /// The minute is part of the key: "next runs" moves on with the clock.
    runs: Memo<(String, i64, bool), Result<(String, Vec<String>), String>>,
}

impl Default for Page {
    fn default() -> Self {
        let s = String::from;
        let now = chrono::Utc::now().timestamp();
        Self {
            tool: "", paste: String::new(), cat: "length", units: ("km", "mi"), value: s("1"), bases: ["255", "FF", "11111111", "377"].map(s), time: [now.to_string(), convert::iso(now * 1000).unwrap_or_default()], millis: false, three: ["100", "50", "80"].map(s), inverse: false,
            hsv: [45.0, 0.13, 0.94], alpha: 1.0, typed: String::new(), second: s("#101010"), saved: vec![], dropper: ui::Job::default(), forget: false, note: None,
            input: String::new(), compact: false, encoding: "base64", decode: false, key: String::new(), old: String::new(), new: String::new(), pattern: String::new(), flags: [false; 4], token: String::new(), visit: 0, qr: Memo::default(), qr_file: ui::Ask::default(), qr_said: None, cron: s("*/15 9-18 * * 1-5"),
            ids: ("UUID v4", 5, String::new()), ulid: String::new(), len: 20, sets: [true; 4], password: String::new(), copy: crate::passwords::copy_secret, lorem: (3, 5, String::new()), tidy: Memo::default(), hashed: Memo::default(), diffed: Memo::default(), matched: Memo::default(), runs: Memo::default(),
        }
    }
}

// ---- the pieces every tool is made of ----

/// How tall the parts that fill the page are.
fn room(ui: &Ui, under: f32) -> f32 {
    (ui.clip_rect().bottom() - ui.cursor().top() - 96.0 - under).clamp(220.0, 620.0)
}
/// A part with its name above and what can be done with it at the right.
fn pane(ui: &mut Ui, title: &str, actions: impl FnOnce(&mut Ui), add: impl FnOnce(&mut Ui)) {
    ui::card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.set_min_height(30.0);
            ui::at_right(ui, actions);
            ui.add(egui::Label::new(RichText::new(title).font(theme::semibold(13.0)).color(P.soft)).truncate());
        });
        ui.add_space(2.0);
        add(ui);
    });
}
/// Text to write in or to read, as tall as asked, with its own scrolling.
fn area(ui: &mut Ui, label: &str, s: &mut dyn egui::TextBuffer, hint: &str, tall: f32) {
    egui::ScrollArea::vertical().id_salt(label).max_height(tall).min_scrolled_height(tall).show(ui, |ui| {
        let rows = ((tall - 22.0) / ui.fonts_mut(|f| f.row_height(&theme::mono(12.5)))) as usize;
        let r = ui.add(egui::TextEdit::multiline(s).id_salt(label).hint_text(hint).font(theme::mono(12.5)).desired_rows(rows).desired_width(f32::INFINITY).margin(10));
        crate::named(&r, label);
    });
}
/// What came out, to read, select and copy.
fn out(ui: &mut Ui, t: &I18n, title: &str, text: &str, tall: f32, actions: impl FnOnce(&mut Ui)) {
    pane(ui, title, |ui| {
        if !text.is_empty() {
            copy(ui, t, text);
        }
        actions(ui);
    }, |ui| area(ui, title, &mut &*text, t.t("devx.json.outPlaceholder"), tall));
}
/// True for a moment after something was copied.
fn just(ui: &Ui, id: egui::Id, copied: bool) -> bool {
    let now = ui.input(|i| i.time);
    if copied {
        ui.data_mut(|d| d.insert_temp(id, now));
    }
    let on = ui.data(|d| d.get_temp::<f64>(id)).is_some_and(|at| now - at < 1.2);
    if on {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
    }
    on
}
fn copy(ui: &mut Ui, t: &I18n, text: &str) {
    let id = ui.next_auto_id().with("copied");
    let on = just(ui, id, false);
    if ui::act(ui, if on { "Check" } else { "Copy" }, if on { t.tx("Copiado", "Copied") } else { t.t("devx.copy") }, true).clicked() {
        ui.ctx().copy_text(text.to_string());
        just(ui, id, true);
    }
}
/// One value of a list: a click on the line copies it.
fn value(ui: &mut Ui, t: &I18n, name: &str, text: &str, wide: f32) {
    let id = ui.scope_id().with(("value", name));
    let on = just(ui, id, false);
    let r = ui::row(ui, name, &format!("{}: {name}. {text}", t.t("devx.copy")), false, 34.0, |ui| {
        ui::at_right(ui, |ui| ui::icon(ui, if on { "Check" } else { "Copy" }, 14.0, if on { P.ok } else { P.muted }));
        if !name.is_empty() {
            let (r, _) = ui.allocate_exact_size(vec2(wide, 20.0), Sense::hover());
            let g = ui::text_in(ui, name, egui::FontId::proportional(12.5), P.muted, wide, 1);
            ui.painter().galley(egui::pos2(r.left(), r.center().y - g.size().y / 2.0), g, P.muted);
        }
        ui.add(egui::Label::new(RichText::new(text).font(theme::mono(12.5)).color(P.text)).truncate().selectable(false));
    });
    if r.clicked() {
        ui.ctx().copy_text(text.to_string());
        just(ui, id, true);
    }
}
/// A short field with its name above; true when the user changed it.
fn field(ui: &mut Ui, label: &str, s: &mut String, size: f32) -> bool {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 5.0;
        let l = ui.label(RichText::new(label).size(12.0).color(P.muted));
        let font = if size > 16.0 { theme::display(size) } else { theme::mono(size) };
        ui.add(egui::TextEdit::singleline(s).id_salt(label).font(font).desired_width(f32::INFINITY).margin(vec2(12.0, 9.0))).labelled_by(l.id).changed()
    }).inner
}
fn bad(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(12.5).color(P.bad));
}
fn note(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(12.0).color(P.muted)).wrap());
}

const MAX_MATCHES: usize = 5000;
fn find(pattern: &str, text: &str, flags: [bool; 4]) -> Matches {
    let on: String = "imsx".chars().zip(flags).filter(|x| x.1).map(|x| x.0).collect();
    let full = if on.is_empty() { pattern.to_string() } else { format!("(?{on}){pattern}") };
    // the limit stops patterns that would take forever
    let re = fancy_regex::RegexBuilder::new(&full).backtrack_limit(500_000).build().map_err(|e| e.to_string())?;
    let (mut parts, mut list, mut last) = (vec![], vec![], 0);
    let (mut byte, mut place) = (0, 0); // the place in letters: in bytes, every accent before it would count twice
    for c in re.captures_iter(text) {
        let c = c.map_err(|e| e.to_string())?;
        if list.len() == MAX_MATCHES {
            parts.push((text[last..].to_string(), false));
            return Ok((parts, list, true));
        }
        let m = c.get(0).expect("the whole match");
        let groups: Vec<&str> = c.iter().skip(1).map(|g| g.map_or("--", |g| g.as_str())).collect();
        place += text[byte..m.start()].chars().count();
        byte = m.start();
        list.push(format!("{:>6}  {}   {}", place, m.as_str(), groups.join(" | ")));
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
    let (old, new): (Vec<_>, Vec<_>) = (old.lines().collect(), new.lines().collect()); // how a line ends is not a change
    let d = similar::TextDiff::configure().timeout(std::time::Duration::from_millis(400)).diff_slices(&old, &new);
    d.iter_all_changes().map(|c| (c.tag(), c.value().to_string())).collect()
}

fn color32(c: Rgba) -> egui::Color32 {
    let [r, g, b, a] = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    egui::Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// A strip of colours to choose a value from 0 to 1 by dragging or with the arrow keys.
fn strip(ui: &mut Ui, label: &str, v: &mut f64, colors: &[egui::Color32]) {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click_and_drag());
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
    edge(ui, rect, r.hovered() || r.has_focus());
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
    fn open(&mut self, tool: &'static str) {
        self.tool = tool;
        match tool {
            "ids" if self.ids.2.is_empty() => self.make_ids(),
            "lorem" if self.lorem.2.is_empty() => self.lorem.2 = lorem(self.lorem.0, self.lorem.1),
            "password" if self.password.is_empty() => self.password = crate::vault::generate(self.len, self.sets).to_string(),
            _ => {}
        }
    }
    /// The pasted text goes to the tool, in the field where it belongs.
    fn take(&mut self, tool: &'static str, code: &'static str) {
        let s = std::mem::take(&mut self.paste);
        let line = s.trim().to_string();
        match tool {
            "jwt" => self.token = line,
            "cron" => self.cron = line,
            "ids" => self.ulid = line,
            "diff" => self.old = s,
            "color" => {
                if let Some(c) = convert::color(&line) {
                    self.set_color(c);
                }
            }
            "timestamp" => {
                let ms = match line.parse::<i64>() {
                    Ok(n) => { self.millis = line.len() > 10; if self.millis { Some(n) } else { n.checked_mul(1000) } }
                    Err(_) => convert::from_iso(&line),
                };
                self.set_time(ms);
            }
            "bases" => {
                let from = if line.starts_with("0b") { 2 } else { 16 };
                self.bases = BASES.map(|(_, to)| convert::rebase(&line, from, to).unwrap_or_default());
            }
            _ => {
                if tool == "encode" && !code.is_empty() {
                    (self.encoding, self.decode) = (code, true);
                }
                self.input = s;
            }
        }
        self.open(tool);
    }

    fn home(&mut self, ui: &mut Ui, t: &I18n) {
        let mut changed = false;
        ui::card(ui, |ui| ui.horizontal_top(|ui| {
            ui::glyph(ui, "Clipboard", ui::here(ui.ctx()).tint, 54.0);
            ui.add_space(8.0);
            ui.vertical(|ui| {
                let name = t.tx("Cole qualquer coisa", "Paste anything");
                ui.label(RichText::new(name).font(theme::display(17.0)).color(P.strong));
                ui.add_space(2.0);
                let hint = t.tx("JSON, token JWT, Base64, link codificado, cor, data, cron… a ferramenta certa abre sozinha", "JSON, JWT token, Base64, encoded link, colour, date, cron… the right tool opens by itself");
                let r = ui.add(egui::TextEdit::multiline(&mut self.paste).id_salt("paste").hint_text(hint).font(theme::mono(12.5)).desired_rows(2).desired_width(f32::INFINITY).margin(10));
                crate::named(&r, name);
                changed = r.changed();
                // Ctrl+V anywhere on this page
                if !r.has_focus() && ui.ctx().memory(|m| m.focused().is_none()) && let Some(s) = ui.input(|i| i.events.iter().find_map(|e| if let egui::Event::Paste(s) = e { Some(s.clone()) } else { None })) {
                    (self.paste, changed) = (s, true);
                }
                ui.add_space(4.0);
                if self.paste.trim().is_empty() {
                    note(ui, t.tx("Tudo roda neste PC: nada do que você cola aqui é enviado.", "Everything runs on this PC: nothing you paste here is sent anywhere."));
                } else {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(t.tx("Usar este texto em", "Use this text in")).color(P.muted));
                        for id in ["encode", "hash", "json", "regex", "diff", "qr"] {
                            let icon = tools().find(|x| x.0 == id).map_or("Code", |x| x.1);
                            if ui::act(ui, icon, &tool_name(t, id), true).clicked() {
                                self.take(id, "");
                            }
                        }
                    });
                }
            });
        }));
        // only what came at once: while somebody types, the page does not run away
        if changed && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_)))) && let Some((tool, code)) = guess(&self.paste, t) {
            self.take(tool, code);
        }
        for (group, items) in TOOLS {
            ui.add_space(4.0);
            ui.label(RichText::new(t.t(&format!("devx.group.{group}"))).font(theme::semibold(12.5)).color(P.muted));
            ui::grid(ui, 215.0, items.len(), |ui, n| {
                let (id, icon, about) = items[n];
                if card(ui, icon, &tool_name(t, id), t.tx(about.0, about.1)).clicked() {
                    self.open(id);
                }
            });
        }
    }

    fn unit(&mut self, ui: &mut Ui, t: &I18n) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
            for c in CATEGORIES {
                let on = self.cat == c.0;
                let icon = ui::icon_image(unit_icon(c.0), 15.0, if on { ui::here(ui.ctx()).tint } else { P.soft });
                if ui::pick(ui, on, (icon, t.t(&format!("devx.cat.{}", c.0)))).clicked() {
                    (self.cat, self.units) = (c.0, (c.1, c.2));
                }
            }
        });
        ui.add_space(4.0);
        let en = t.lang == dh_core::i18n::Lang::En;
        let Some(c) = CATEGORIES.iter().find(|c| c.0 == self.cat) else { return };
        let shown = |n: f64| { let s = convert::number(n); if en { s } else { s.replace('.', ",") } };
        let name = |id: &str| c.3.iter().find(|x| x.0 == id).map(|x| convert::unit_name(t, c.0, x)).unwrap_or_default();
        let combo = |ui: &mut Ui, id: &'static str, u: &mut &'static str| {
            let r = ui::combo(id).width(ui.available_width() - 8.0).selected_text(name(u)).show_ui(ui, |ui| for x in c.3 { ui::choice(ui, u, x.0, convert::unit_name(t, c.0, x)); });
            crate::named(&r.response, id);
        };
        let mut swap = false;
        ui.columns(2, |ui| {
            pane(&mut ui[0], t.tx("De", "From"), |ui| swap = ui::act(ui, "ArrowRightLeft", t.t("devx.swap"), true).clicked(), |ui| {
                combo(ui, t.tx("De", "From"), &mut self.units.0);
                ui.add_space(4.0);
                let r = ui.add(egui::TextEdit::singleline(&mut self.value).font(theme::display(28.0)).desired_width(f32::INFINITY).margin(vec2(14.0, 9.0)));
                crate::named(&r, t.t("devx.value"));
            });
            let result = convert::parse(&self.value, en).map(|v| shown(convert::convert(self.cat, self.units.0, self.units.1, v)));
            pane(&mut ui[1], t.tx("Para", "To"), |ui| if let Some(s) = &result { copy(ui, t, s) }, |ui| {
                combo(ui, t.tx("Para", "To"), &mut self.units.1);
                ui.add_space(4.0);
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 53.0), Sense::hover());
                let s = result.as_deref().unwrap_or("--");
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{}: {s}", t.t("devx.result"))));
                let g = ui::text_in(ui, s, theme::display(28.0), P.strong, r.width() - 14.0, 1);
                ui.painter().galley(egui::pos2(r.left() + 14.0, r.center().y - g.size().y / 2.0), g, P.strong);
            });
        });
        if swap {
            std::mem::swap(&mut self.units.0, &mut self.units.1);
        }
        let Some(v) = convert::parse(&self.value, en) else { return bad(ui, t.t("devx.notNumber")) };
        read_as(ui, t, &[("", &self.value)]);
        ui::card(ui, |ui| {
            ui::grid(ui, 270.0, c.3.len(), |ui, n| {
                let u = &c.3[n];
                value(ui, t, &convert::unit_name(t, c.0, u), &shown(convert::convert(self.cat, self.units.0, u.0, v)), 128.0);
            });
            match self.cat {
                "data" => note(ui, t.t("devx.dataHelp")),
                "datarate" => note(ui, t.t("devx.rateHelp")),
                _ => {}
            }
        });
    }

    fn bases(&mut self, ui: &mut Ui, t: &I18n) {
        ui::card(ui, |ui| {
            for (i, (k, from)) in BASES.into_iter().enumerate() {
                if field(ui, t.t(k), &mut self.bases[i], 17.0) {
                    for (j, (_, to)) in BASES.into_iter().enumerate().filter(|x| x.0 != i) {
                        self.bases[j] = convert::rebase(&self.bases[i], from, to).unwrap_or_default();
                    }
                }
                if !self.bases[i].is_empty() && convert::rebase(&self.bases[i], from, 10).is_none() {
                    bad(ui, t.t("devx.invalidInput"));
                }
                ui.add_space(4.0);
            }
            note(ui, t.t("devx.basesHelp"));
        });
    }

    fn set_time(&mut self, ms: Option<i64>) {
        let Some(ms) = ms else { return };
        self.time = [ms.div_euclid(if self.millis { 1 } else { 1000 }).to_string(), convert::iso(ms).unwrap_or_default()];
    }
    fn timestamp(&mut self, ui: &mut Ui, t: &I18n) {
        let read = |s: &str, millis: bool| s.trim().parse::<i64>().ok().and_then(|n| n.checked_mul(if millis { 1 } else { 1000 }));
        ui.columns(2, |ui| {
            let mut now = false;
            pane(&mut ui[0], t.t("devx.input"), |ui| now = ui::act(ui, "Clock", t.t("devx.now"), true).clicked(), |ui| {
                ui.horizontal(|ui| {
                    let was = read(&self.time[0], self.millis);
                    let a = ui::choice(ui, &mut self.millis, false, t.t("devx.seconds")).changed();
                    if ui::choice(ui, &mut self.millis, true, t.t("devx.milliseconds")).changed() || a {
                        self.set_time(was);
                    }
                });
                ui.add_space(4.0);
                if field(ui, "Unix", &mut self.time[0], 17.0) {
                    self.time[1] = read(&self.time[0], self.millis).and_then(convert::iso).unwrap_or_default();
                }
                ui.add_space(4.0);
                if field(ui, "ISO 8601 (UTC)", &mut self.time[1], 17.0) {
                    self.time[0] = convert::from_iso(&self.time[1]).map(|ms| ms.div_euclid(if self.millis { 1 } else { 1000 }).to_string()).unwrap_or_default();
                }
            });
            if now {
                self.set_time(Some(chrono::Utc::now().timestamp_millis()));
            }
            pane(&mut ui[1], t.t("devx.result"), |_| {}, |ui| match read(&self.time[0], self.millis).and_then(|ms| Some((ms, convert::local(ms)?, convert::iso(ms)?))) {
                Some((ms, local, iso)) => {
                    let (day, hour) = local.split_once(' ').unwrap_or((&local, ""));
                    ui.label(RichText::new(hour).font(theme::display(34.0)).color(P.strong));
                    ui.label(RichText::new(format!("{day}  {}", t.t("devx.local").to_lowercase())).color(P.soft));
                    ui.add_space(8.0);
                    for (n, v) in [(t.t("devx.local"), local.as_str()), ("ISO 8601 (UTC)", &iso), (t.tx("Unix em segundos", "Unix in seconds"), &ms.div_euclid(1000).to_string()), (t.tx("Unix em ms", "Unix in ms"), &ms.to_string())] {
                        value(ui, t, n, v, 130.0);
                    }
                }
                None => bad(ui, t.t("devx.invalidInput")),
            });
        });
    }

    fn rule3(&mut self, ui: &mut Ui, t: &I18n) {
        let en = t.lang == dh_core::i18n::Lang::En;
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui::choice(ui, &mut self.inverse, false, (ui::icon_image("TrendingUp", 15.0, P.soft), t.t("devx.r3.direct")));
                ui::choice(ui, &mut self.inverse, true, (ui::icon_image("ArrowDownUp", 15.0, P.soft), t.t("devx.r3.inverse")));
                ui::tip(ui, t.tx("Direta: quando um dobra, o outro dobra. Inversa: quando um dobra, o outro cai pela metade.", "Direct: when one doubles, so does the other. Inverse: when one doubles, the other halves."));
            });
            ui.add_space(10.0);
            let n = [0, 1, 2].map(|i: usize| convert::parse(&self.three[i], en));
            let x = if let [Some(a), Some(b), Some(c)] = n { convert::rule_of_three(a, b, c, self.inverse) } else { None };
            let x = x.map_or("--".into(), convert::number);
            let x = if en { x } else { x.replace('.', ",") };
            let wide = ((ui.available_width() - 130.0) / 2.0).min(300.0);
            let [a, b, c] = &mut self.three;
            for (l, r) in [((&mut *a, "A"), (Some(&mut *b), "B")), ((&mut *c, "C"), (None, "X"))] {
                ui.horizontal(|ui| {
                    let cell = |ui: &mut Ui, s: Option<&mut String>, name: &str| ui.vertical(|ui| {
                        ui.set_width(wide);
                        match s {
                            Some(s) => _ = field(ui, name, s, 26.0),
                            None => {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(name).size(12.0).color(P.muted));
                                });
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(&x).font(theme::display(34.0)).color(P.strong));
                                    if x != "--" {
                                        copy(ui, t, &x);
                                    }
                                });
                            }
                        }
                    });
                    cell(ui, Some(l.0), l.1);
                    let (m, _) = ui.allocate_exact_size(vec2(110.0, 66.0), Sense::hover());
                    ui.painter().text(m.center() + vec2(0.0, 12.0), egui::Align2::CENTER_CENTER, t.tx("está para", "is to"), egui::FontId::proportional(13.0), P.muted);
                    cell(ui, r.0, r.1);
                });
                ui.add_space(8.0);
            }
            read_as(ui, t, &[("A = ", &self.three[0]), ("B = ", &self.three[1]), ("C = ", &self.three[2])]);
        });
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
        if let Some(n) = &self.note {
            ui::notice(ui, P.bad, n);
        }
        let c = convert::from_hsv(self.hsv, self.alpha);
        let mut pick = None;
        ui.columns(2, |ui| {
            ui::card(&mut ui[0], |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;
                self.picker(ui, t, c);
                ui.horizontal(|ui| {
                    if ui::go(ui, "Crosshair", t.tx("Conta-gotas", "Eyedropper"), !self.dropper.running()).on_hover_text(t.t("devx.eyedropper")).clicked() {
                        self.note = None;
                        self.dropper.start(ui.ctx(), crate::overlay::color);
                    }
                    if ui::act(ui, "Star", t.t("devx.save"), true).clicked() {
                        self.keep_color();
                    }
                });
            });
            ui::card(&mut ui[1], |ui| {
                let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::hover());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, convert::hex(c)));
                swatch(ui, rect, c, 10.0);
                ui.add_space(4.0);
                for (name, v) in convert::written(c) {
                    value(ui, t, name, &v, 54.0);
                }
                ui.add_space(4.0);
                if field(ui, t.tx("Colar uma cor", "Paste a colour"), &mut self.typed, 13.0) && let Some(c) = convert::color(&self.typed) {
                    let typed = std::mem::take(&mut self.typed);
                    self.set_color(c);
                    self.typed = typed;
                }
                if !self.typed.trim().is_empty() && convert::color(&self.typed).is_none() {
                    bad(ui, t.t("devx.invalidColor"));
                }
            });
        });
        if !self.saved.is_empty() {
            pane(ui, t.t("devx.history"), |ui| self.forget |= ui::icon_button(ui, "Trash2", t.t("devx.clear")).clicked(), |ui| ui.horizontal_wrapped(|ui| {
                for h in &self.saved {
                    let Some(c) = convert::color(h) else { continue };
                    let (r, resp) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::click());
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, h));
                    let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::FAST);
                    swatch(ui, r.shrink(2.0 - 2.0 * hot), c, 9.0);
                    if hot > 0.0 {
                        ui.painter().rect_stroke(r, 10, egui::Stroke::new(1.5, P.corona.gamma_multiply(hot)), egui::StrokeKind::Inside);
                    }
                    if resp.on_hover_text(h).clicked() {
                        pick = Some(c);
                    }
                }
            }).inner);
        }
        self.contrast(ui, t, c);
        if let Some(c) = pick {
            self.set_color(c);
        }
        if self.forget && let Some(yes) = ui::confirm(ui.ctx(), t, "colors-clear", t.tx("Limpar as cores recentes?", "Clear the recent colours?"), t.tx("A lista não pode ser recuperada.", "The list cannot be recovered."), t.t("devx.clear")) {
            self.forget = false;
            if yes {
                let was = std::mem::take(&mut self.saved);
                self.write_colors(was);
            }
        }
    }
    fn picker(&mut self, ui: &mut Ui, t: &I18n, c: Rgba) {
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 214.0), Sense::click_and_drag());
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
        edge(ui, rect, r.hovered() || r.has_focus());
        mark(ui, egui::pos2(egui::lerp(rect.x_range(), self.hsv[1] as f32), egui::lerp(rect.y_range(), 1.0 - self.hsv[2] as f32)), r.has_focus());
        let mut h = self.hsv[0] / 360.0;
        strip(ui, t.t("devx.hue"), &mut h, &[0, 60, 120, 180, 240, 300, 360].map(|h| color32(convert::from_hsv([f64::from(h), 1.0, 1.0], 1.0))));
        self.hsv[0] = (h * 360.0).min(359.99);
        strip(ui, t.t("devx.alpha"), &mut self.alpha, &[color32([c[0], c[1], c[2], 0.0]), color32([c[0], c[1], c[2], 1.0])]);
    }
    fn contrast(&mut self, ui: &mut Ui, t: &I18n, c: Rgba) {
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui::section(ui, t.t("devx.contrast"));
            ui::tip(ui, t.tx("Quanto o texto se destaca do fundo. AA é o mínimo para texto comum, AAA o ideal.", "How much text stands out from what is behind it. AA is the least for plain text, AAA is ideal."));
        });
        let second = convert::color(&self.second).map(|c| [c[0], c[1], c[2], 1.0]);
        let over = [("devx.onWhite", Some([1.0; 4])), ("devx.onBlack", Some([0.0, 0.0, 0.0, 1.0])), ("devx.onCustom", second)];
        ui::grid(ui, 250.0, 3, |ui, n| ui::card(ui, |ui| {
            let (name, over) = over[n];
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::hover());
            ui.painter().rect(r, 8, over.map_or(P.bg, color32), egui::Stroke::new(1.0, P.line_strong), egui::StrokeKind::Inside);
            if over.is_some() {
                ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, t.t("devx.sample"), theme::semibold(15.0), color32(c));
            }
            ui.horizontal(|ui| {
                ui.set_min_height(30.0);
                ui::at_right(ui, |ui| match over.map(|o| convert::contrast(c, o)) {
                    Some(r) => {
                        for (what, min) in [("AAA", 7.0), ("AA", 4.5)] {
                            let (ok, big) = (r >= min, r >= if min < 5.0 { 3.0 } else { 4.5 });
                            let s = if ok { what.to_string() } else if big { format!("{what} {}", t.t("devx.large")) } else { format!("{what} {}", t.tx("não", "no")) };
                            ui::badge(ui, &s, if ok { P.ok } else if big { P.warn } else { P.bad });
                        }
                        ui.label(RichText::new(format!("{}:1", t.num((r * 100.0).floor() / 100.0, 2))).font(theme::semibold(13.5)).color(P.strong));
                    }
                    None => bad(ui, t.t("devx.invalidColor")),
                });
                if n == 2 {
                    let r = ui.add(egui::TextEdit::singleline(&mut self.second).font(theme::mono(12.0)).desired_width(ui.available_width().min(84.0)).margin(6));
                    crate::named(&r, t.t("devx.secondColor"));
                } else {
                    ui.add(egui::Label::new(RichText::new(t.t(name)).color(P.muted)).truncate());
                }
            });
        }));
        if self.alpha < 1.0 {
            note(ui, t.t("devx.alphaNote"));
        }
    }

    fn encode(&mut self, ui: &mut Ui, t: &I18n) {
        ui.horizontal(|ui| {
            for (id, name) in [("base64", "Base64"), ("url", "URL"), ("html", "HTML")] {
                ui::choice(ui, &mut self.encoding, id, name);
            }
            ui.add_space(14.0);
            ui::choice(ui, &mut self.decode, false, (ui::icon_image("Lock", 15.0, P.soft), t.t("devx.encode")));
            ui::choice(ui, &mut self.decode, true, (ui::icon_image("Unlock", 15.0, P.soft), t.t("devx.decode")));
        });
        ui.add_space(4.0);
        let tall = room(ui, 0.0);
        // shortcut: runs on every frame; fine for what fits in a text box
        let r = transform(self.encoding, &self.input, !self.decode, "");
        let mut swap = false;
        ui.columns(2, |ui| {
            pane(&mut ui[0], t.t("devx.input"), |_| {}, |ui| area(ui, t.t("devx.input"), &mut self.input, t.tx("Cole ou escreva aqui", "Paste or write here"), tall));
            match &r {
                Ok(s) => out(&mut ui[1], t, t.t("devx.output"), s, tall, |ui| if !s.is_empty() {
                    swap = ui::act(ui, "ArrowRightLeft", t.t("devx.swap"), true).on_hover_text(t.t("devx.useAsInput")).clicked();
                }),
                Err(_) => pane(&mut ui[1], t.t("devx.output"), |_| {}, |ui| bad(ui, t.t("devx.invalidInput"))),
            }
        });
        if swap && let Ok(s) = r {
            self.input = s;
            self.decode = !self.decode;
        }
    }

    fn json(&mut self, ui: &mut Ui, t: &I18n) {
        let tall = room(ui, 0.0);
        ui.columns(2, |ui| {
            pane(&mut ui[0], t.t("devx.input"), |_| {}, |ui| area(ui, "JSON", &mut self.input, t.t("devx.json.ph"), tall));
            let mut compact = self.compact;
            let modes = |ui: &mut Ui| {
                ui::choice(ui, &mut compact, true, t.t("devx.json.minify"));
                ui::choice(ui, &mut compact, false, t.t("devx.json.format"));
            };
            let empty = self.input.trim().is_empty();
            match self.tidy.get((self.input.clone(), self.compact), |(s, c)| if s.trim().is_empty() { Ok(String::new()) } else { reindent(s, if *c { 0 } else { 2 }).map_err(|e| e.to_string()) }) {
                Ok(s) => out(&mut ui[1], t, if empty { t.t("devx.result") } else { t.t("devx.jsonValid") }, s, tall, modes),
                Err(e) => pane(&mut ui[1], t.tx("JSON com erro", "JSON with a mistake"), modes, |ui| ui::notice(ui, P.bad, &json_mistake(t, e))),
            }
            self.compact = compact;
        });
    }

    fn hash(&mut self, ui: &mut Ui, t: &I18n) {
        let tall = room(ui, 72.0);
        ui.columns(2, |ui| {
            pane(&mut ui[0], t.t("devx.hash.in"), |_| {}, |ui| {
                area(ui, t.t("devx.hash.in"), &mut self.input, t.t("devx.hash.placeholder"), tall);
                ui.add_space(6.0);
                field(ui, t.tx("Chave HMAC (opcional)", "HMAC key (optional)"), &mut self.key, 13.0);
            });
            pane(&mut ui[1], t.t("devx.result"), |_| {}, |ui| {
                for (n, v) in self.hashed.get((self.input.clone(), self.key.clone()), |(s, k)| hashes(s.as_bytes(), k.as_bytes())) {
                    value(ui, t, n, v, 104.0);
                }
            });
        });
    }

    fn diff(&mut self, ui: &mut Ui, t: &I18n) {
        let empty = self.old.is_empty() && self.new.is_empty();
        let tall = if empty { room(ui, 0.0) } else { 170.0 };
        ui.columns(2, |c| {
            pane(&mut c[0], t.t("devx.diff.old"), |_| {}, |ui| area(ui, t.t("devx.diff.old"), &mut self.old, t.t("devx.diff.oldPh"), tall));
            pane(&mut c[1], t.t("devx.diff.new"), |_| {}, |ui| area(ui, t.t("devx.diff.new"), &mut self.new, t.t("devx.diff.newPh"), tall));
        });
        if empty {
            return;
        }
        use similar::ChangeTag::{Delete, Equal, Insert};
        let d = self.diffed.get((self.old.clone(), self.new.clone()), |(a, b)| diff(a, b));
        let n = |k| d.iter().filter(|x| x.0 == k).count();
        if n(Equal) == d.len() {
            return ui::notice(ui, P.ok, t.t("devx.diff.none"));
        }
        let (more, less) = (n(Insert), n(Delete));
        pane(ui, t.tx("O que mudou", "What changed"), |ui| {
            ui::badge(ui, &format!("+{more} {}", t.tx("novas", "added")), P.ok);
            ui::badge(ui, &format!("-{less} {}", t.tx("removidas", "removed")), P.bad);
        }, |ui| {
            egui::ScrollArea::both().id_salt("diff").max_height(420.0).auto_shrink([false, true]).show_rows(ui, 20.0, d.len(), |ui, rows| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (k, s) in &d[rows] {
                    let (sign, color) = match k { Insert => ("+", P.ok), Delete => ("-", P.bad), Equal => (" ", P.muted) };
                    let at = ui.painter().add(egui::Shape::Noop);
                    let r = ui.horizontal(|ui| {
                        ui.set_min_height(20.0);
                        ui.add(egui::Label::new(RichText::new(format!(" {sign} {s}")).font(theme::mono(12.5)).color(if *k == Equal { P.muted } else { P.text })).extend());
                    }).response.rect;
                    if *k != Equal {
                        let line = egui::Rect::from_x_y_ranges(ui.max_rect().left()..=ui.max_rect().right().max(r.right()), r.y_range());
                        ui.painter().set(at, egui::Shape::rect_filled(line, 0, color.gamma_multiply(0.13)));
                    }
                }
            });
        });
    }

    fn regex(&mut self, ui: &mut Ui, t: &I18n) {
        ui::card(ui, |ui| {
            field(ui, t.t("devx.pattern"), &mut self.pattern, 15.0);
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for (on, (f, help)) in self.flags.iter_mut().zip([("i", t.tx("ignorar maiúsculas", "ignore case")), ("m", t.tx("^ e $ em cada linha", "^ and $ on each line")), ("s", t.tx(". inclui quebras de linha", ". includes line breaks")), ("x", t.tx("ignorar espaços no padrão", "ignore spaces in the pattern"))]) {
                    ui::check(ui, on, format!("{f}: {help}"));
                }
            });
        });
        let tall = room(ui, 0.0);
        ui.columns(2, |ui| {
            pane(&mut ui[0], t.t("devx.testText"), |_| {}, |ui| area(ui, t.t("devx.testText"), &mut self.input, t.tx("O texto onde procurar", "The text to search in"), tall));
            let found = (!self.pattern.is_empty()).then(|| self.matched.get((self.pattern.clone(), self.input.clone(), self.flags), |(p, s, f)| find(p, s, *f)));
            pane(&mut ui[1], t.t("devx.matches"), |ui| if let Some(Ok((_, list, more))) = found {
                ui::badge(ui, &format!("{}{}", t.num(list.len() as f64, 0), if *more { "+" } else { "" }), if list.is_empty() { P.muted } else { P.ok });
            }, |ui| match found {
                None => {
                    note(ui, t.tx("Escreva uma expressão. Exemplos para começar:", "Write a pattern. Examples to start with:"));
                    for (n, p) in [(t.tx("Números", "Numbers"), r"\d+"), ("E-mail", r"[\w.+-]+@[\w-]+\.[\w.]+"), ("URL", r"https?://\S+"), (t.tx("Data", "Date"), r"(\d{2})/(\d{2})/(\d{4})")] {
                        if ui::row(ui, n, &format!("{n}: {p}"), false, 34.0, |ui| _ = ui::lines(ui, n, "")).on_hover_text(p).clicked() {
                            self.pattern = p.into();
                        }
                    }
                }
                Some(Err(e)) => ui::notice(ui, P.bad, e),
                Some(Ok((parts, list, _))) => {
                    let mut job = egui::text::LayoutJob::default();
                    job.wrap.max_width = ui.available_width();
                    for (s, hit) in parts {
                        let mut f = egui::TextFormat::simple(theme::mono(12.5), if *hit { P.ink } else { P.soft });
                        if *hit {
                            f.background = P.corona;
                        }
                        job.append(s, 0.0, f);
                    }
                    egui::ScrollArea::vertical().id_salt("marked").max_height(tall * 0.55).show(ui, |ui| ui.label(job));
                    ui.add_space(4.0);
                    egui::ScrollArea::both().id_salt("list").max_height(tall * 0.4).show_rows(ui, 17.0, list.len(), |ui, rows| for l in &list[rows] {
                        ui.add(egui::Label::new(RichText::new(l).font(theme::mono(12.0))).extend());
                    });
                }
            });
        });
    }

    fn jwt(&mut self, ui: &mut Ui, t: &I18n) {
        let tall = room(ui, 0.0);
        let r = (!self.token.trim().is_empty()).then(|| jwt(&self.token));
        ui.columns(2, |ui| {
            let v: serde_json::Value = r.iter().flatten().next().and_then(|r| serde_json::from_str(&r.1).ok()).unwrap_or_default();
            let when = |k: &str| v[k].as_f64().map(|s| s * 1000.0).filter(|ms| ms.abs() < 8.64e15).map(|ms| ms as i64).and_then(|ms| Some((ms, convert::local(ms)?)));
            let exp = when("exp").map(|(ms, s)| (ms < chrono::Utc::now().timestamp_millis(), s));
            pane(&mut ui[0], t.t("devx.jwtToken"), |ui| if let Some((gone, _)) = &exp {
                ui::badge(ui, if *gone { t.tx("Expirado", "Expired") } else { t.tx("No prazo", "Not expired") }, if *gone { P.warn } else { P.ok });
            }, |ui| {
                area(ui, t.t("devx.jwtToken"), &mut self.token, "eyJhbGciOi...", tall - 92.0);
                ui.add_space(4.0);
                if let Some((_, s)) = when("iat") {
                    note(ui, &format!("{} {s}", t.t("devx.issuedAt")));
                }
                if let Some((gone, s)) = &exp {
                    note(ui, &format!("{} {s}", t.t(if *gone { "devx.expired" } else { "devx.expiresAt" })));
                }
                ui.horizontal(|ui| {
                    ui::icon(ui, "ShieldAlert", 15.0, P.soft);
                    note(ui, t.tx("A assinatura não é verificada.", "The signature is not verified."));
                    ui::tip(ui, t.t("devx.jwtNoVerify"));
                });
            });
            let ui = &mut ui[1];
            match &r {
                Some(Err(e)) => pane(ui, t.t("devx.invalidJwt"), |_| {}, |ui| ui::notice(ui, P.bad, e)),
                r => {
                    let (h, p) = r.iter().flatten().next().map_or(("", ""), |r| (&r.0, &r.1));
                    out(ui, t, "Payload", p, (tall - 170.0).max(110.0), |_| {});
                    out(ui, t, "Header", h, 96.0, |_| {});
                }
            }
        });
    }

    fn qr(&mut self, ui: &mut Ui, t: &I18n) {
        if let Some(r) = self.qr_file.poll() {
            self.qr_said = Some(r);
        }
        let (tall, ctx) = (room(ui, 0.0), ui.ctx().clone());
        ui.columns(2, |ui| {
            pane(&mut ui[0], t.tx("Texto ou link", "Text or link"), |_| {}, |ui| area(ui, t.tx("Texto ou link", "Text or link"), &mut self.input, "https://", tall));
            let typed = !self.input.trim().is_empty();
            let made = self.qr.get(if typed { self.input.clone() } else { String::new() }, |s| {
                let q = (!s.is_empty()).then(|| qr(s)).flatten()?;
                let drawn = ctx.load_texture("qr", q.clone(), egui::TextureOptions::NEAREST);
                Some((q, drawn))
            });
            let (mut save, mut copied) = (false, false);
            let id = egui::Id::unique("qr-copied");
            pane(&mut ui[1], "QR Code", |ui| if made.is_some() {
                save = ui::act(ui, "Download", t.tx("Salvar PNG", "Save PNG"), !self.qr_file.running()).clicked();
                let on = just(ui, id, false);
                copied = ui::act(ui, if on { "Check" } else { "Image" }, if on { t.tx("Copiado", "Copied") } else { t.tx("Copiar imagem", "Copy picture") }, true).clicked();
            }, |ui| {
                match made {
                    Some((q, drawn)) => {
                        let wide = ui.available_width();
                        // whole points for each square: a thin one would be read wrong
                        let ppp = ctx.pixels_per_point();
                        let side = ((wide.min(tall) * ppp / q.resolution()[0] as f32).floor().max(1.0) * q.resolution()[0] as f32 / ppp).min(wide);
                        ui.vertical_centered(|ui| {
                            let (r, resp) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
                            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "QR Code"));
                            ui.painter().image(drawn.id(), r, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                        });
                    }
                    None if typed => ui::notice(ui, P.bad, t.tx("Este texto não cabe em um QR Code: o máximo é perto de 2.900 letras.", "This text does not fit in a QR code: the most is about 2,900 letters.")),
                    None => note(ui, t.tx("Escreva ao lado e aponte a câmera do celular para o código.", "Write beside it and point the camera of a phone at the code.")),
                }
                match &self.qr_said {
                    Some(Ok(f)) => if ui::act(ui, "FolderOpen", t.tx("Mostrar o arquivo salvo", "Show the saved file"), true).clicked() {
                        dh_core::sys::show_in_folder(f);
                    },
                    Some(Err(e)) => ui::notice(ui, P.bad, e),
                    None => {}
                }
            });
            let Some((q, _)) = made.as_ref().filter(|_| save || copied) else { return };
            let big = enlarged(q);
            if copied {
                ctx.copy_image(big);
                just(&ui[1], id, true);
            } else {
                self.qr_said = None;
                self.qr_file.open(&ctx, move |d| {
                    let to = d.add_filter("PNG", &["png"]).set_file_name("qrcode.png").save_file()?;
                    Some(save_qr(&big, &to).map(|()| to))
                });
            }
        });
    }

    fn cron(&mut self, ui: &mut Ui, t: &I18n) {
        let now = chrono::Local::now().naive_local();
        ui.columns(2, |ui| {
            let r = self.runs.get((self.cron.clone(), now.and_utc().timestamp() / 60, t.lang == dh_core::i18n::Lang::En), |(s, ..)| {
                let c = convert::Cron::parse(s, t)?;
                Ok((c.explain(t), c.next(now, 8).iter().map(|d| d.format("%Y-%m-%d %H:%M").to_string()).collect()))
            });
            let text = self.cron.clone();
            pane(&mut ui[0], t.tx("Expressão cron", "Cron expression"), |ui| copy(ui, t, &text), |ui| {
                let e = ui.add(egui::TextEdit::singleline(&mut self.cron).font(theme::mono(20.0)).desired_width(f32::INFINITY).margin(vec2(14.0, 10.0)));
                crate::named(&e, t.t("devx.cronExpr"));
                note(ui, t.tx("minuto   hora   dia   mês   dia da semana", "minute   hour   day   month   weekday"));
                ui.add_space(8.0);
                match r {
                    Ok((s, _)) => _ = ui.add(egui::Label::new(RichText::new(s).font(theme::display(18.0)).color(P.strong)).wrap()),
                    Err(e) => ui::notice(ui, P.bad, e),
                }
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
                    for (e, pt, en) in [("*/5 * * * *", "A cada 5 minutos", "Every 5 minutes"), ("0 * * * *", "De hora em hora", "Every hour"), ("0 9 * * *", "Todo dia às 9h", "Every day at 9"), ("0 9 * * 1-5", "Dias úteis às 9h", "Weekdays at 9"), ("0 0 1 * *", "Todo dia 1º", "On the 1st"), ("0 3 * * 0", "Domingo às 3h", "Sunday at 3")] {
                        if ui::pick(ui, self.cron.trim() == e, t.tx(pt, en)).clicked() {
                            self.cron = e.into();
                        }
                    }
                });
            });
            pane(&mut ui[1], t.t("devx.nextRuns"), |_| {}, |ui| match r {
                Ok((_, next)) if next.is_empty() => ui::notice(ui, P.warn, t.tx("Nenhuma execução nos próximos 30 anos: essa data não existe.", "No run in the next 30 years: that date does not exist.")),
                Ok((_, next)) => for (n, s) in next.iter().enumerate() {
                    ui.push_id(n, |ui| value(ui, t, &format!("{}", n + 1), s, 20.0));
                },
                Err(_) => note(ui, "--"),
            });
        });
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(30));
    }

    fn make_ids(&mut self) {
        let ms = chrono::Utc::now().timestamp_millis() as u64;
        self.ids.2 = (0..self.ids.1).map(|_| match self.ids.0 { "ULID" => ulid(ms), "UUID v7" => uuid(Some(ms)), _ => uuid(None) }).collect::<Vec<_>>().join("\n");
    }
    fn ids(&mut self, ui: &mut Ui, t: &I18n) {
        let mut new = false;
        ui::card(ui, |ui| ui.horizontal_wrapped(|ui| {
            for (k, help) in [("UUID v4", t.tx("Totalmente aleatório", "Fully random")), ("UUID v7", t.tx("Começa pela data: fica em ordem", "Starts with the date: stays in order")), ("ULID", t.tx("Curto e em ordem de data", "Short and in date order"))] {
                new |= ui::choice(ui, &mut self.ids.0, k, k).on_hover_text(help).changed();
            }
            ui.add_space(12.0);
            let l = ui.label(RichText::new(t.t("devx.quantity")).color(P.muted));
            ui.add(egui::DragValue::new(&mut self.ids.1).range(1..=1000)).labelled_by(l.id);
            ui.add_space(12.0);
            new |= ui::go(ui, "RefreshCw", t.t("devx.generate"), true).clicked();
        }));
        if new {
            self.make_ids();
        }
        let tall = room(ui, 0.0);
        ui.columns(2, |ui| {
            out(&mut ui[0], t, t.t("devx.result"), &self.ids.2, tall, |_| {});
            pane(&mut ui[1], t.t("devx.ulidDate"), |_| {}, |ui| {
                field(ui, "ULID", &mut self.ulid, 15.0);
                if !self.ulid.trim().is_empty() {
                    ui.add_space(6.0);
                    match ulid_time(&self.ulid).and_then(convert::local) {
                        Some(s) => value(ui, t, t.t("devx.local"), &s, 110.0),
                        None => bad(ui, t.t("devx.invalidUlid")),
                    }
                }
            });
        });
    }

    fn password(&mut self, ui: &mut Ui, t: &I18n) {
        ui::card(ui, |ui| ui.horizontal_top(|ui| {
            let bits = entropy(&self.password);
            let (k, c) = match bits { ..28.0 => ("veryWeak", P.bad), ..40.0 => ("weak", P.bad), ..60.0 => ("fair", P.warn), ..80.0 => ("strong", P.ok), _ => ("veryStrong", P.ok) };
            ui.vertical(|ui| {
                ui.set_width(130.0);
                ui.vertical_centered(|ui| {
                    ui::ring(ui, 118.0, Some((bits / 128.0) as f32), c, t.tx("Força", "Strength"), &t.num(bits, 0));
                    if !self.password.is_empty() {
                        ui::badge(ui, t.t(&format!("devx.{k}")), c);
                    }
                    note(ui, t.tx("bits de entropia", "bits of entropy"));
                });
            });
            ui.add_space(16.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 10.0;
                let r = ui.add(egui::TextEdit::singleline(&mut self.password).hint_text(t.t("devx.typeToCheck")).font(theme::mono(20.0)).desired_width(f32::INFINITY).margin(vec2(14.0, 11.0)));
                crate::named(&r, t.t("devx.checkStrength"));
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t.t("devx.length")).color(P.muted));
                    ui.spacing_mut().slider_width = (ui.available_width() - 90.0).min(420.0);
                    let r = ui.add(egui::Slider::new(&mut self.len, 8..=64));
                    crate::named(&r, t.t("devx.length"));
                });
                ui.horizontal_wrapped(|ui| for (on, n) in self.sets.iter_mut().zip(["a-z", "A-Z", "0-9", "!@#"]) {
                    ui::check(ui, on, n);
                });
                ui.horizontal(|ui| {
                    if ui::go(ui, "RefreshCw", t.t("devx.genPassword"), self.sets.contains(&true)).clicked() {
                        self.password = crate::vault::generate(self.len, self.sets).to_string();
                    }
                    if !self.password.is_empty() {
                        // like the vault: out of the history of Windows and of the cloud, and it goes away by itself
                        let id = ui.next_auto_id().with("copied");
                        let on = just(ui, id, false);
                        let r = ui::act(ui, if on { "Check" } else { "Copy" }, if on { t.tx("Copiado", "Copied") } else { t.t("devx.copy") }, true);
                        if r.on_hover_text(t.tx("Some sozinha da área de transferência em 20 segundos e fica fora do histórico do Windows (Win+V).", "It leaves the clipboard by itself in 20 seconds and stays out of the Windows history (Win+V).")).clicked() && (self.copy)(&self.password) {
                            just(ui, id, true);
                        }
                    }
                });
                ui.horizontal_top(|ui| {
                    ui::icon(ui, "ShieldCheck", 15.0, P.soft);
                    note(ui, t.t("devx.pwLocal"));
                    ui::tip(ui, t.t("devx.entropyNote"));
                });
            });
        }));
    }

    fn lorem(&mut self, ui: &mut Ui, t: &I18n) {
        let mut new = false;
        ui::card(ui, |ui| ui.horizontal(|ui| {
            for (k, v, most) in [("devx.paragraphs", &mut self.lorem.0, 100), ("devx.sentences", &mut self.lorem.1, 20)] {
                let l = ui.label(RichText::new(t.t(k)).color(P.muted));
                new |= ui.add(egui::DragValue::new(v).range(1..=most)).labelled_by(l.id).changed();
                ui.add_space(8.0);
            }
            new |= ui::go(ui, "RefreshCw", t.t("devx.generate"), true).clicked();
        }));
        if new {
            self.lorem.2 = lorem(self.lorem.0, self.lorem.1);
        }
        let tall = room(ui, 0.0);
        out(ui, t, t.t("devx.result"), &self.lorem.2, tall, |_| {});
    }
}

const BASES: [(&str, u32); 4] = [("devx.dec", 10), ("devx.hex", 16), ("devx.bin", 2), ("devx.oct", 8)];

/// A tool to open: smaller than `ui::tile`, so that all of them fit in the window.
fn card(ui: &mut Ui, icon: &'static str, name: &str, about: &str) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 62.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{name}. {about}")));
    let tint = ui::here(ui.ctx()).tint;
    let hot = ui::surface(ui, r, &resp, tint, false);
    ui::glyph_at(ui, icon, tint, egui::Rect::from_center_size(egui::pos2(r.left() + 32.0, r.center().y), egui::Vec2::splat(38.0)), hot);
    let mut y = r.center().y - 18.0;
    for (s, f, c) in [(name, theme::semibold(13.5), P.strong), (about, egui::FontId::proportional(11.5), ui::quiet(hot))] {
        let g = ui::text_in(ui, s, f, c, r.width() - 72.0, 1);
        let tall = g.size().y;
        ui.painter().galley(egui::pos2(r.left() + 60.0, y), g, c);
        y += tall + 3.0;
    }
    if resp.hovered() { resp.on_hover_text(about) } else { resp }
}
/// A colour over squares, so that its transparency is seen.
fn swatch(ui: &Ui, r: egui::Rect, c: Rgba, side: f32) {
    let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(r));
    if c[3] < 1.0 {
        p.rect_filled(r, 0, egui::Color32::from_gray(90));
        for y in 0..(r.height() / side).ceil() as usize {
            for x in (y % 2..(r.width() / side).ceil() as usize).step_by(2) {
                p.rect_filled(egui::Rect::from_min_size(r.min + side * vec2(x as f32, y as f32), egui::Vec2::splat(side)), 0, egui::Color32::from_gray(150));
            }
        }
    }
    p.rect_filled(r, 0, color32(c));
    edge(ui, r, false);
}
/// Rounds the corners of something painted square, and draws its line.
fn edge(ui: &Ui, r: egui::Rect, hot: bool) {
    ui.painter().rect_stroke(r.expand(4.0), 12, egui::Stroke::new(5.0, P.card), egui::StrokeKind::Inside);
    ui.painter().rect_stroke(r, 8, egui::Stroke::new(1.0, if hot { P.corona } else { P.line_strong }), egui::StrokeKind::Inside);
}

impl dh_core::Page for Page {
    fn start(&mut self, _: &egui::Context) {
        self.saved = settings::load::<Vec<String>>("devtools-colors");
        self.saved.retain(|h| convert::color(h).is_some());
    }
    fn open_tab(&mut self, t: &str) {
        if let Some(x) = tools().find(|x| x.0 == t) {
            self.open(x.0);
        }
    }
    /// What may be a secret does not wait here for whoever opens the page next, nor does what was made out of it.
    fn hidden(&mut self, _: &mut Cx) {
        self.password.clear();
        for s in [&mut self.token, &mut self.key] {
            s.zeroize();
        }
        self.hashed = Memo::default();
        self.visit += 1;
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let Some(now) = tools().find(|x| x.0 == self.tool) else {
            ui::head(ui, t, |_| {});
            return self.home(ui, t);
        };
        ui::page(ui, &tool_name(t, now.0), t.tx(now.2.0, now.2.1), |ui| if ui::act(ui, "LayoutGrid", t.tx("Todas as ferramentas", "All tools"), true).clicked() {
            self.tool = "";
        });
        // the others, one click away
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(3.0, 4.0);
            for (n, (_, items)) in TOOLS.iter().enumerate() {
                if n > 0 {
                    ui.add_space(12.0);
                }
                for (id, icon, _) in *items {
                    let on = now.0 == *id;
                    let r = ui::pick(ui, on, ui::icon_image(icon, 17.0, if on { ui::here(ui.ctx()).tint } else { P.soft }));
                    crate::named(&r, &tool_name(t, id));
                    if r.on_hover_text(tool_name(t, id)).clicked() && !on {
                        self.open(id);
                    }
                }
            }
        });
        ui.add_space(6.0);
        let secret = matches!(now.0, "jwt" | "hash" | "password");
        ui.push_id((now.0, if secret { self.visit } else { 0 }), |ui| match now.0 {
            "color" => self.color(ui, t),
            "bases" => self.bases(ui, t),
            "timestamp" => self.timestamp(ui, t),
            "rule3" => self.rule3(ui, t),
            "json" => self.json(ui, t),
            "encode" => self.encode(ui, t),
            "hash" => self.hash(ui, t),
            "diff" => self.diff(ui, t),
            "regex" => self.regex(ui, t),
            "jwt" => self.jwt(ui, t),
            "cron" => self.cron(ui, t),
            "qr" => self.qr(ui, t),
            "ids" => self.ids(ui, t),
            "password" => self.password(ui, t),
            "lorem" => self.lorem(ui, t),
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
        let deep = |n| "[".repeat(n) + "1" + &"]".repeat(n);
        assert!(reindent(&deep(400), 2).is_ok() && reindent(&deep(100_000), 2).is_err() && reindent(&deep(100_000), 0).unwrap() == deep(100_000));
    }
    #[test]
    fn a_mistake_in_json_is_told_in_words() {
        let say = |lang, s: &str| json_mistake(&I18n::new(lang), &reindent(s, 2).unwrap_err().to_string());
        use dh_core::i18n::Lang::{En, Pt};
        for (s, pt) in [
            ("a@b", "Linha 1, coluna 1: falta um valor, ou sobra uma vírgula"), ("{\"a\": 1", "Linha 1, coluna 7: o texto acaba antes de fechar"), ("[1,\n]", "Linha 2, coluna 1: falta um valor, ou sobra uma vírgula"),
            ("[1 2]", "Linha 1, coluna 4: falta uma vírgula, ou fechar"), ("{\"a\" 1}", "Linha 1, coluna 6: faltam os dois-pontos"), ("{a: 1}", "Linha 1, coluna 2: falta um nome entre aspas duplas, ou sobra uma vírgula"), ("1 2", "Linha 1, coluna 3: há texto depois do fim"),
        ] {
            assert_eq!(say(Pt, s), pt);
        }
        assert_eq!(say(En, "a@b"), "Line 1, column 1: expected value");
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
        assert_eq!(find("c", "ação c", [false; 4]).unwrap().1[0], "     5  c   "); // counted in letters
        assert_eq!(find("", &"a".repeat(6000), [false; 4]).unwrap().1.len(), MAX_MATCHES);
        // a pattern that explodes gives an error, not a frozen window
        assert!(find(r"(a+)+(?=\1b)$", &"a".repeat(60), [false; 4]).is_err());
    }
    #[test]
    fn text_tools() {
        use similar::ChangeTag::{Delete, Equal, Insert};
        let all = |a, b| diff(a, b).into_iter().map(|x| (x.0, x.1)).collect::<Vec<_>>();
        let is = |t, s: &str| (t, s.to_string());
        assert_eq!(all("a\nb\nc", "a\nx\nc\r\n"), [is(Equal, "a"), is(Delete, "b"), is(Insert, "x"), is(Equal, "c")]);
        assert_eq!(all("a\nb", "a\nb\nc"), [is(Equal, "a"), is(Equal, "b"), is(Insert, "c")]);
        let l = lorem(2, 3);
        assert!(l.starts_with("Lorem ipsum ") && l.split("\n\n").count() == 2 && l.matches('.').count() == 6);
        assert!((entropy("aA1!") - 4.0 * 95f64.log2()).abs() < 1e-9 && entropy("") == 0.0);
        assert!(entropy("aaaaaaaaaaaaaaaaaaaa") < 28.0 && entropy("12345678901234567890") < 28.0);
    }

    #[test]
    fn what_is_pasted_chooses_the_tool() {
        let t = I18n::new(dh_core::i18n::Lang::En);
        for (s, tool) in [
            ("eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.x", "jwt"), (" {\"a\": 1}\n", "json"), ("[1, 2]", "json"), ("{\"a\": }", "json"),
            ("#ff8800", "color"), ("rgb(1, 2, 3)", "color"), ("*/5 * * * *", "cron"), ("@daily", "cron"), ("1700000000", "timestamp"),
            ("1700000000000", "timestamp"), ("2024-02-29T10:00:00Z", "timestamp"), ("0xFF", "bases"), ("0b101", "bases"), ("01ARYZ6S41TSV4RRFFQ69G5FAV", "ids"),
            ("https://a.b/?q=a%20b", "encode"), ("a &lt; b", "encode"), ("SGVsbG8gd29ybGQ=", "encode"),
            // could be anything: the person chooses
            ("", ""), ("password", ""), ("hello world", ""), ("5", ""), ("1 2 3 4 5", ""), ("[a-z]+", ""), ("d41d8cd98f00b204e9800998ecf8427e", ""), ("Tom & Jerry", ""), ("100%", ""), ("@home", ""), ("a-b-çé-1234567", ""),
        ] {
            assert_eq!(guess(s, &t).map_or("", |g| g.0), tool, "{s}");
        }
        // and lands in its field
        let mut p = Page { paste: "1700000000000".into(), ..Default::default() };
        p.take("timestamp", "");
        assert_eq!((p.tool, p.millis, p.time[1].as_str(), p.paste.as_str()), ("timestamp", true, "2023-11-14T22:13:20.000Z", ""));
        let mut p = Page { paste: "0xff".into(), ..Default::default() };
        p.take("bases", "");
        assert_eq!(p.bases, ["255", "FF", "11111111", "377"]);
        let mut p = Page { paste: "a%20b".into(), ..Default::default() };
        p.take("encode", "url");
        assert!(p.decode && p.encoding == "url" && p.input == "a%20b");
    }

    #[test]
    fn a_qr_code_that_a_phone_reads() {
        let q = qr("https://darkhub.example").unwrap();
        let (n, dark) = (q.resolution()[0], |x: usize, y: usize| q.pixels()[y * q.resolution()[0] + x] == egui::Color32::BLACK);
        assert!(n == q.resolution()[1] && (n - 8) % 4 == 1, "a side of 17 + 4 x version");
        assert!((0..n).all(|i| (0..4).all(|m| !dark(i, m) && !dark(m, i) && !dark(i, n - 1 - m))), "a white margin of four");
        assert!((0..7).all(|i| dark(4 + i, 4) && dark(4, 4 + i) && dark(n - 5 - i, 4)), "the squares of three corners");
        let big = enlarged(&q);
        let by = big.resolution()[0] / n;
        assert!(big.resolution()[0] >= 1024 && big.pixels()[(5 * by - 1) * big.resolution()[0] + 5 * by - 1] == egui::Color32::BLACK && big.pixels()[4 * by - 1] == egui::Color32::WHITE);
        let f = std::env::temp_dir().join(format!("dh-qr-{}.png", std::process::id()));
        save_qr(&big, &f).unwrap();
        let read = image::open(&f).unwrap().to_luma8();
        std::fs::remove_file(&f).unwrap();
        assert!(read.pixels().zip(big.pixels()).all(|(a, b)| a.0[0] == b.r()));
        assert!(qr(&"a".repeat(2_900)).is_some() && qr(&"a".repeat(3_000)).is_none());
    }
    /// What may be a secret goes when the page is left, also out of what Ctrl+Z remembers.
    #[test]
    fn secrets_do_not_wait_for_the_next_person() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let sensors = dh_core::sensors::Sensors::start(|| {});
        let t = I18n::new(dh_core::i18n::Lang::En);
        let label = t.t("devx.jwtToken").to_string();
        let mut h = egui_kittest::Harness::builder().with_size(vec2(1100.0, 900.0)).build_ui_state(move |ui, p: &mut Page| {
            if ui.ctx().cumulative_frame_nr() == 0 {
                egui_extras::install_image_loaders(ui.ctx());
                theme::install(ui.ctx());
            }
            if p.paste == "leave" {
                p.paste.clear();
                dh_core::Page::hidden(p, &mut Cx { t: &t, sensors: &sensors, go: &mut None });
            }
            dh_core::Page::show(p, ui, &mut Cx { t: &t, sensors: &sensors, go: &mut None });
        }, Page { tool: "jwt", key: "k".into(), ..Default::default() });
        h.run_steps(2);
        let field = |h: &egui_kittest::Harness<'_, Page>| h.get_all_by_label(&label).find(|n| n.accesskit_node().is_text_input()).unwrap().focus();
        field(&h);
        h.run_steps(2);
        h.event(egui::Event::Text("eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.x".into()));
        h.run_steps(8);
        assert!(!h.state().token.is_empty());
        h.state_mut().paste = "leave".into();
        h.run_steps(2);
        assert!(h.state().token.is_empty() && h.state().key.is_empty());
        field(&h);
        h.run_steps(8);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        h.run_steps(2);
        assert_eq!(h.state().token, "");
    }

    /// Every tool, with its example values, draws in both languages.
    #[test]
    fn every_tool_draws() {
        use dh_core::i18n::Lang;
        let sensors = dh_core::sensors::Sensors::start(|| {});
        for lang in [Lang::Pt, Lang::En] {
            for id in tools().map(|x| x.0).chain([""]) {
                let mut p = Page { cat: "area", units: ("m2", "ha"), input: "a@b".into(), old: "a".into(), new: "b".into(), pattern: "@".into(), token: "eyJhbGciOiJIUzI1NiJ9.eyJleHAiOjF9.x".into(), saved: vec!["#FFFFFF80".into()], alpha: 0.5, password: "abc".into(), ..Default::default() };
                dh_core::Page::open_tab(&mut p, id);
                assert_eq!(p.tool, id);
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
