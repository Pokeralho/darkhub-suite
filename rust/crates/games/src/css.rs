//! The part of a layout's CSS that is drawn natively: colours, text, background, border, spacing and alignment.
//! The text comes from shared codes: it never fails, loads nothing and says what it left out.
use crate::layout::color;
use eframe::egui::Color32;

/// Same limit as the Electron editor.
pub const MAX: usize = 20_000;
/// For the editor's help.
pub const DRAWN: &str = "color, background, opacity, font-size, font-weight, font-family, letter-spacing, text-shadow, text-align, justify-content, gap, padding, margin, border, border-radius, box-shadow";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Part {
    Whole,
    Block,
    Head,
    Label,
    Value,
    Unit,
    Prefix,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tone {
    Good,
    Warn,
    Bad,
}
/// One element being drawn.
#[derive(Clone, Copy)]
pub struct At<'a> {
    pub part: Part,
    pub id: &'a str,
    pub kind: &'a str,
    pub tone: Option<Tone>,
    /// Inside the title line of a graph.
    pub head: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Len {
    Px(f32),
    Em(f32),
}
impl Len {
    fn px(self, size: f32) -> f32 {
        match self {
            Self::Px(x) => x,
            Self::Em(x) => x * size,
        }.clamp(-400.0, 400.0)
    }
}
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Shadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color32,
}
#[derive(Clone, PartialEq, Debug)]
enum Prop {
    Color(Color32),
    Back(Color32),
    Opacity(f32),
    Size(Len),
    Weight(f32),
    Mono(bool),
    Spacing(Len),
    TextShadow(Option<Shadow>),
    Align(f32),
    Justify(f32),
    /// Between lines, between columns.
    Gap(Len, Len),
    /// Top, right, bottom, left.
    Pad([Option<Len>; 4]),
    Margin([Option<Len>; 4]),
    Border(Option<(Len, Color32)>),
    BorderWidth(Len),
    BorderColor(Color32),
    Radius(Len),
    BoxShadow(Option<Shadow>),
}
impl Prop {
    fn fits(&self, p: Part) -> bool {
        use Prop::*;
        match self {
            Color(_) | Size(_) | Weight(_) | Mono(_) | Spacing(_) => true,
            Back(_) | Opacity(_) => p != Part::Head,
            TextShadow(_) => !matches!(p, Part::Unit | Part::Prefix),
            Justify(_) => p == Part::Block,
            _ => matches!(p, Part::Whole | Part::Block),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
struct Sel {
    part: Part,
    id: Option<String>,
    kind: Option<String>,
    tone: Option<Tone>,
    head: bool,
    in_value: bool,
    weight: u32,
}
impl Sel {
    fn hits(&self, at: &At) -> bool {
        self.part == at.part
            && self.id.as_deref().is_none_or(|i| i == at.id)
            && self.kind.as_deref().is_none_or(|k| k == at.kind)
            && self.tone.is_none_or(|t| at.tone == Some(t))
            && (!self.head || at.head)
            // the unit of a graph's title is not inside a value
            && (!self.in_value || !at.head)
    }
}
#[derive(Clone, PartialEq, Debug)]
struct Rule {
    sel: Sel,
    prop: Prop,
    important: bool,
}
#[derive(Clone, Default, Debug)]
pub struct Sheet {
    /// Weakest first.
    rules: Vec<Rule>,
    /// What is not drawn, as written.
    pub ignored: Vec<String>,
}

/// How text looks; what is inside an element starts from it.
#[derive(Clone, PartialEq, Debug)]
pub struct Text {
    pub color: Color32,
    /// The colour was asked for, it is not the theme's.
    pub own: bool,
    pub size: f32,
    pub weight: f32,
    pub mono: bool,
    pub spacing: f32,
    pub shadow: Option<Shadow>,
    pub align: f32,
    pub opacity: f32,
    pub back: Color32,
}
/// The box around an element.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Area {
    pub back: Color32,
    pub opacity: Option<f32>,
    pub justify: Option<f32>,
    pub gap: Option<(f32, f32)>,
    pub pad: [f32; 4],
    pub margin: [f32; 4],
    pub border: Option<(f32, Color32)>,
    pub radius: f32,
    pub shadow: Option<Shadow>,
}

fn put(p: &Prop, t: &mut Text, a: &mut Area) {
    let s = t.size;
    let sides = |to: &mut [f32; 4], v: &[Option<Len>; 4]| to.iter_mut().zip(v).for_each(|(to, v)| if let Some(v) = v { *to = v.px(s) });
    match p {
        Prop::Color(c) => (t.color, t.own) = (*c, true),
        Prop::Back(c) => (t.back, a.back) = (*c, *c),
        Prop::Opacity(o) => (t.opacity, a.opacity) = (*o, Some(*o)),
        Prop::Size(_) => {}
        Prop::Weight(w) => t.weight = *w,
        Prop::Mono(m) => t.mono = *m,
        Prop::Spacing(l) => t.spacing = l.px(s).clamp(-20.0, 60.0),
        Prop::TextShadow(x) => t.shadow = *x,
        Prop::Align(x) => t.align = *x,
        Prop::Justify(x) => a.justify = Some(*x),
        Prop::Gap(y, x) => a.gap = Some((y.px(s), x.px(s))),
        Prop::Pad(v) => sides(&mut a.pad, v),
        Prop::Margin(v) => sides(&mut a.margin, v),
        Prop::Border(b) => a.border = b.map(|(w, c)| (w.px(s), c)),
        Prop::BorderWidth(w) => a.border = Some((w.px(s), a.border.map_or(t.color, |b| b.1))),
        Prop::BorderColor(c) => a.border = a.border.map(|b| (b.0, *c)),
        Prop::Radius(r) => a.radius = r.px(s),
        Prop::BoxShadow(x) => a.shadow = *x,
    }
}
fn all<'a>(props: impl Iterator<Item = &'a Prop> + Clone, t: &mut Text, a: &mut Area) {
    // the size first: "em" in the others counts from it, "em" in it from the element outside
    let outer = t.size;
    for p in props.clone() {
        if let Prop::Size(l) = p {
            t.size = l.px(outer).clamp(4.0, 160.0);
        }
    }
    props.for_each(|p| put(p, t, a));
}
impl Sheet {
    /// `important` ones win over what a block sets for itself; the others only over the theme.
    pub fn apply(&self, at: &At, important: bool, t: &mut Text, a: &mut Area) {
        let hits = self.rules.iter().filter(|r| r.important == important && r.sel.hits(at)
            // a plain `.val` colour does not hide the warning one
            && !(!important && matches!(r.prop, Prop::Color(_)) && r.sel.tone.is_none() && at.part == Part::Value && matches!(at.tone, Some(Tone::Warn | Tone::Bad))));
        all(hits.map(|r| &r.prop), t, a);
    }
}
/// The style map of one block, `{"fontSize": 14, "textAlign": "center"}`.
pub fn style(map: &serde_json::Map<String, serde_json::Value>, t: &mut Text, a: &mut Area) {
    let props: Vec<Prop> = map.iter().take(40).filter_map(|(k, v)| {
        let name: String = k.chars().flat_map(|c| c.is_ascii_uppercase().then_some('-').into_iter().chain([c.to_ascii_lowercase()])).collect();
        let v = v.as_str().map(str::to_string).or_else(|| v.as_f64().map(|n| n.to_string()))?;
        let px = matches!(k.as_str(), "fontSize" | "padding" | "margin" | "borderRadius" | "gap") && v.trim().parse::<f32>().is_ok();
        prop(&name, &if px { format!("{}px", v.trim()) } else { v })
    }).collect();
    all(props.iter(), t, a);
}
/// A border as the theme writes it.
pub fn border(s: &str) -> Option<(f32, Color32)> {
    match prop("border", s)? {
        Prop::Border(b) => b.map(|(w, c)| (w.px(13.0), c)),
        _ => None,
    }
}
pub fn is_mono(family: &str) -> bool {
    let f = family.to_lowercase();
    ["mono", "consol", "courier"].iter().any(|m| f.contains(m))
}

// ------------------------------------------------------------------- reading
/// Where one of `stops` is, outside quotes and parentheses.
fn find(s: &str, stops: &[u8]) -> Option<usize> {
    let (mut quote, mut deep, mut skip) = (0u8, 0u32, false);
    for (i, &c) in s.as_bytes().iter().enumerate() {
        match c {
            _ if skip => skip = false,
            b'\\' => skip = true,
            _ if quote != 0 => if c == quote || c == b'\n' { quote = 0 },
            b'"' | b'\'' => quote = c,
            _ if deep == 0 && stops.contains(&c) => return Some(i),
            b'(' => deep += 1,
            b')' => deep = deep.saturating_sub(1),
            _ => {}
        }
    }
    None
}
fn parts(s: &str, by: u8) -> Vec<&str> {
    let (mut v, mut rest) = (vec![], s);
    while let Some(i) = find(rest, &[by]) {
        v.push(&rest[..i]);
        rest = &rest[i + 1..];
    }
    v.push(rest);
    v.into_iter().map(str::trim).filter(|p| !p.is_empty()).collect()
}
fn len(s: &str) -> Option<Len> {
    let num = |s: &str| s.parse::<f32>().ok().filter(|x| x.is_finite());
    if let Some(x) = s.strip_suffix("px") {
        return num(x).map(Len::Px);
    }
    if let Some(x) = s.strip_suffix("rem") {
        return num(x).map(|x| Len::Px(x * 16.0));
    }
    if let Some(x) = s.strip_suffix("em") {
        return num(x).map(Len::Em);
    }
    num(s).filter(|x| *x == 0.0).map(Len::Px)
}
fn positive(s: &str) -> Option<Len> {
    len(s).filter(|l| matches!(l, Len::Px(x) | Len::Em(x) if *x >= 0.0))
}
fn sides(v: &[&str]) -> Option<[Option<Len>; 4]> {
    let v: Vec<_> = v.iter().map(|x| positive(x)).collect::<Option<_>>()?;
    Some(match v[..] {
        [a] => [a, a, a, a],
        [a, b] => [a, b, a, b],
        [a, b, c] => [a, b, c, b],
        [a, b, c, d] => [a, b, c, d],
        _ => return None,
    }.map(Some))
}
fn shadow(v: &[&str], spread: bool) -> Option<Shadow> {
    let c: Vec<_> = v.iter().filter_map(|x| color(x)).collect();
    let l: Vec<_> = v.iter().filter_map(|x| len(x)).map(|l| l.px(13.0).clamp(-60.0, 60.0)).collect();
    let max = if spread { 4 } else { 3 };
    (c.len() == 1 && c.len() + l.len() == v.len() && (2..=max).contains(&l.len()) && l.get(2).is_none_or(|b| *b >= 0.0))
        .then(|| Shadow { x: l[0], y: l[1], blur: l.get(2).copied().unwrap_or(0.0), spread: l.get(3).copied().unwrap_or(0.0), color: c[0] })
}
fn prop(name: &str, value: &str) -> Option<Prop> {
    let value = value.trim().to_lowercase();
    // spaces inside rgb( ) do not split
    let v = parts(&value, b' ');
    let one = || if v.len() == 1 { Some(v[0]) } else { None };
    if let Some((what, side)) = name.split_once('-').filter(|(w, _)| matches!(*w, "padding" | "margin")) {
        let i = ["top", "right", "bottom", "left"].iter().position(|s| *s == side)?;
        let mut l = [None; 4];
        l[i] = Some(positive(one()?)?);
        return Some(if what == "padding" { Prop::Pad(l) } else { Prop::Margin(l) });
    }
    Some(match name {
        "color" => Prop::Color(color(&value)?),
        "background" | "background-color" => Prop::Back(if value == "none" { Color32::TRANSPARENT } else { color(&value)? }),
        "opacity" => {
            let o = match one()?.strip_suffix('%') {
                Some(p) => p.parse::<f32>().ok()? / 100.0,
                None => value.parse::<f32>().ok()?,
            };
            Prop::Opacity(o.is_finite().then(|| o.clamp(0.0, 1.0))?)
        }
        "font-size" => Prop::Size(match one()?.strip_suffix('%') {
            Some(p) => positive(&format!("{}em", p.parse::<f32>().ok()? / 100.0))?,
            None => positive(v[0])?,
        }),
        "font-weight" => Prop::Weight(match one()? {
            "normal" => 400.0,
            "bold" => 700.0,
            n => n.parse::<f32>().ok().filter(|n| (1.0..=1000.0).contains(n))?,
        }),
        "font-family" if !value.is_empty() => Prop::Mono(is_mono(&value)),
        "letter-spacing" => Prop::Spacing(if value == "normal" { Len::Px(0.0) } else { len(one()?)? }),
        "text-shadow" => Prop::TextShadow(if value == "none" { None } else { Some(shadow(&v, false)?) }),
        "box-shadow" => Prop::BoxShadow(if value == "none" { None } else { Some(shadow(&v, true)?) }),
        "text-align" | "justify-content" => {
            let x = match one()? {
                "left" | "start" | "flex-start" => 0.0,
                "center" => 0.5,
                "right" | "end" | "flex-end" => 1.0,
                _ => return None,
            };
            if name == "text-align" { Prop::Align(x) } else { Prop::Justify(x) }
        }
        "gap" => match v[..] {
            [a] => Prop::Gap(positive(a)?, positive(a)?),
            [a, b] => Prop::Gap(positive(a)?, positive(b)?),
            _ => return None,
        },
        "padding" => Prop::Pad(sides(&v)?),
        "margin" => Prop::Margin(sides(&v)?),
        "border" => match v[..] {
            ["none"] | ["0"] => Prop::Border(None),
            [w, "solid", c] => Prop::Border(Some((positive(w)?, color(c)?))),
            _ => return None,
        },
        "border-width" => Prop::BorderWidth(positive(one()?)?),
        "border-color" => Prop::BorderColor(color(&value)?),
        "border-radius" => Prop::Radius(positive(one()?)?),
        _ => return None,
    })
}
fn selector(s: &str) -> Option<Sel> {
    let mut o = Sel { part: Part::Whole, id: None, kind: None, tone: None, head: false, in_value: false, weight: 0 };
    let mut last = -1;
    for step in s.split_ascii_whitespace() {
        // each step goes further in: box, block, title line, value or label, unit
        let mut level = None;
        let mut rest = step;
        while !rest.is_empty() {
            let mark = rest.chars().next().filter(|c| matches!(c, '.' | '#'))?;
            let end = rest[1..].find(['.', '#']).map_or(rest.len(), |i| i + 1);
            let name = &rest[1..end];
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')) {
                return None;
            }
            rest = &rest[end..];
            o.weight += if mark == '#' { 100 } else { 1 };
            let (l, part) = match (mark, name) {
                ('#', "box") | ('.', "custom") => (0, Part::Whole),
                ('.', "w") => (1, Part::Block),
                ('#', _) => {
                    o.id = Some(name.strip_prefix("w-")?.into());
                    (1, Part::Block)
                }
                ('.', "ghead") => {
                    o.head = true;
                    (2, Part::Head)
                }
                ('.', "lbl") => (3, Part::Label),
                ('.', "val") => (3, Part::Value),
                ('.', "good" | "warn" | "bad") => {
                    o.tone = Some(match name {
                        "good" => Tone::Good,
                        "warn" => Tone::Warn,
                        _ => Tone::Bad,
                    });
                    (3, Part::Value)
                }
                ('.', "unit") => (4, Part::Unit),
                ('.', "pre") => (4, Part::Prefix),
                (_, k) => {
                    let k = k.strip_prefix("w-").filter(|k| matches!(*k, "metrics" | "value" | "graph" | "bars" | "stats" | "text" | "sep" | "spacer"))?;
                    o.kind = Some(if k == "sep" { "separator" } else { k }.into());
                    (1, Part::Block)
                }
            };
            if level.is_some_and(|x| x != (l, part)) {
                return None;
            }
            level = Some((l, part));
        }
        let (l, part) = level?;
        // nothing goes inside a label, no value inside a title line
        if l <= last || o.part == Part::Label || o.head && part == Part::Value {
            return None;
        }
        o.in_value |= part == Part::Value;
        (last, o.part) = (l, part);
    }
    (last >= 0).then_some(o)
}

pub fn parse(css: &str) -> Sheet {
    let mut clean = String::new();
    let mut rest = css.char_indices().nth(MAX).map_or(css, |(i, _)| &css[..i]);
    while let Some(i) = rest.find("/*") {
        clean += &rest[..i];
        clean.push(' ');
        rest = rest[i + 2..].find("*/").map_or("", |e| &rest[i + 2 + e + 2..]);
    }
    clean += rest;
    let mut o = Sheet::default();
    let mut skip = |s: String| {
        let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
        let s = if s.chars().count() > 90 { s.chars().take(87).collect::<String>() + "..." } else { s };
        if !s.is_empty() && o.ignored.len() < 100 && !o.ignored.contains(&s) {
            o.ignored.push(s);
        }
    };
    let mut rest = clean.as_str();
    while let Some(i) = find(rest, b"{};") {
        let head = rest[..i].trim();
        let open = rest.as_bytes()[i] == b'{';
        rest = &rest[i + 1..];
        if !open {
            skip(head.into());
            continue;
        }
        // its end, over what may be nested
        let (mut end, mut deep) = (0, 1);
        while deep > 0 {
            let Some(j) = find(&rest[end..], b"{}") else {
                end = rest.len();
                break;
            };
            deep = if rest.as_bytes()[end + j] == b'{' { deep + 1 } else { deep - 1 };
            end += j + 1;
        }
        let body = &rest[..end];
        let body = if deep == 0 { &body[..body.len() - 1] } else { body };
        rest = &rest[end..];
        if head.starts_with('@') {
            skip(head.into());
            continue;
        }
        let mut sels = vec![];
        for s in parts(head, b',') {
            match selector(s) {
                Some(x) => sels.push((s, x)),
                None => skip(format!("{s} {{ }}")),
            }
        }
        for d in parts(body, b';') {
            let (text, important) = match d.rsplit_once('!') {
                Some((a, b)) if b.trim().eq_ignore_ascii_case("important") => (a, true),
                _ => (d, false),
            };
            let p = text.split_once(':').and_then(|(n, v)| prop(&n.trim().to_ascii_lowercase(), v));
            for (name, sel) in &sels {
                match &p {
                    Some(p) if p.fits(sel.part) => o.rules.push(Rule { sel: sel.clone(), prop: p.clone(), important }),
                    _ => skip(format!("{name} {{ {d} }}")),
                }
            }
        }
    }
    skip(rest.into());
    o.rules.sort_by_key(|r| r.sel.weight); // stable: the last one written wins
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    const T: Text = Text { color: Color32::WHITE, own: false, size: 10.0, weight: 600.0, mono: true, spacing: 0.0, shadow: None, align: 0.0, opacity: 1.0, back: Color32::TRANSPARENT };
    fn at(part: Part, tone: Option<Tone>) -> At<'static> {
        At { part, id: "a1", kind: "metrics", tone, head: false }
    }
    fn get(css: &str, at: At) -> (Text, Area) {
        let (mut t, mut a) = (T, Area::default());
        let s = parse(css);
        s.apply(&at, false, &mut t, &mut a);
        s.apply(&at, true, &mut t, &mut a);
        (t, a)
    }
    #[test]
    fn the_strongest_rule_wins() {
        let css = "#w-a1 { color: #00f; font-size: 2em; padding: .5em 4px } /* no } */ .w-metrics{color:red;padding-left:1px} .w{color:lime} #w-zz{color:cyan}";
        let (t, a) = get(css, at(Part::Block, None));
        assert_eq!((t.color, t.size, a.pad), (Color32::BLUE, 20.0, [10.0, 4.0, 10.0, 4.0]));
        assert_eq!(get("#w-a1{color:#00f} .w{color:red !important}", at(Part::Block, None)).0.color, Color32::RED);
        // a warning stays visible unless it is changed by name
        let css = ".val{color:blue} .val.warn{color:rgb(255, 0, 0)}";
        assert_eq!(get(css, at(Part::Value, None)).0.color, Color32::BLUE);
        assert_eq!(get(css, at(Part::Value, Some(Tone::Warn))).0.color, Color32::RED);
        assert_eq!(get(css, at(Part::Value, Some(Tone::Bad))).0.color, Color32::WHITE);
        let (_, a) = get("#box.custom{border:2px solid #fff;border-color:red;border-radius:9px;box-shadow:0 0 18px rgba(34, 211, 238, .35);gap:4px 1em}", at(Part::Whole, None));
        assert_eq!((a.border, a.radius, a.gap, a.shadow.unwrap().blur), (Some((2.0, Color32::RED)), 9.0, Some((4.0, 10.0)), 18.0));
        let map = serde_json::json!({"fontSize": 14, "textAlign": "center", "borderRadius": "5", "textShadow": "0 0 10px #d946ef", "color": "url(x)"});
        let (mut t, mut a) = (T, Area::default());
        style(map.as_object().unwrap(), &mut t, &mut a);
        assert_eq!((t.size, t.align, a.radius, t.shadow.unwrap().blur, t.own), (14.0, 0.5, 5.0, 10.0, false));
    }
    #[test]
    fn what_is_not_drawn_is_named() {
        let s = parse("@import url(\"https://x/a;b\"); .w > .val{color:red} .val{transform:scale(2); color:red; padding:4px} @media (x){.w{color:red}} .lbl{background:url(https://t/{p})} .w:hover{color:red}");
        assert_eq!(s.ignored, ["@import url(\"https://x/a;b\")", ".w > .val { }", ".val { transform:scale(2) }", ".val { padding:4px }", "@media (x)", ".lbl { background:url(https://t/{p}) }", ".w:hover { }"]);
        assert_eq!(s.rules.len(), 1);
        for bad in [".unit .val", ".lbl .unit", "#box.val", ".ghead .val", "div", "#other", ".", ".w..val"] {
            assert!(selector(bad).is_none(), "{bad}");
        }
    }
    #[test]
    fn no_text_breaks_it() {
        let words = [".w", "{", "}", ";", ":", "(", ")", "\"", "'", "\\", "/*", "*/", "@", "é", "#", "#é1", "#ééé", "color", "padding", "1e39px", "NaNem", "-5px", "!important", ",", "\n", "rgb(", "%", "font-size", "inf", " ", "border", "solid"];
        let mut seed = 7u64;
        for _ in 0..4000 {
            let s: String = (0..24).map(|_| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                words[(seed >> 33) as usize % words.len()]
            }).collect();
            let (t, a) = get(&s, at(Part::Block, None));
            assert!(t.size.is_finite() && a.pad.iter().all(|p| p.is_finite() && *p >= 0.0), "{s}");
        }
        assert!(parse(&".w{".repeat(9000)).rules.is_empty());
        assert_eq!(parse(&"x;".repeat(9999)).ignored.len(), 1);
    }
}
