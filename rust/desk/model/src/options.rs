//! What can be chosen of each widget, of the ring, of the bars, of the dock and of the Start menu. The panels of the editor
//! are made from these lists, and who draws reads the same ones: an option that is here is one that works.
use crate::custom::{self, Clock};
use crate::files::Config;
use crate::games::COUNT;
use crate::shell::{Edge, Kind, Layout, Surface, Widget};
use serde_json::Value;

/// A value, and its name in Portuguese and in English.
pub type Named = (&'static str, &'static str, &'static str);
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    Flag { or: bool },
    /// The first one is what it is when nothing was chosen.
    Pick(&'static [Named]),
    /// `sign`: what is written after it: `%`, or nothing.
    Count { from: u32, to: u32, step: u32, or: u32, sign: &'static str },
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Opt {
    pub key: &'static str,
    pub pt: &'static str,
    pub en: &'static str,
    pub ask: Ask,
}
const fn flag(key: &'static str, pt: &'static str, en: &'static str, or: bool) -> Opt {
    Opt { key, pt, en, ask: Ask::Flag { or } }
}
const fn pick(key: &'static str, pt: &'static str, en: &'static str, l: &'static [Named]) -> Opt {
    Opt { key, pt, en, ask: Ask::Pick(l) }
}
const fn count(key: &'static str, pt: &'static str, en: &'static str, from: u32, to: u32, or: u32) -> Opt {
    Opt { key, pt, en, ask: Ask::Count { from, to, step: 1, or, sign: "" } }
}
const fn percent(key: &'static str, pt: &'static str, en: &'static str, from: u32, to: u32, or: u32) -> Opt {
    Opt { key, pt, en, ask: Ask::Count { from, to, step: 5, or, sign: "%" } }
}

/// Time zones as Windows names them, by a city that people know.
pub const ZONES: [Named; 20] = [
    ("", "Deste PC", "Of this PC"),
    ("E. South America Standard Time", "Brasília", "Brasília"),
    ("Argentina Standard Time", "Buenos Aires", "Buenos Aires"),
    ("Eastern Standard Time", "Nova York", "New York"),
    ("Central Standard Time", "Chicago", "Chicago"),
    ("Mountain Standard Time", "Denver", "Denver"),
    ("Pacific Standard Time", "Los Angeles", "Los Angeles"),
    ("UTC", "UTC", "UTC"),
    ("GMT Standard Time", "Londres e Lisboa", "London and Lisbon"),
    ("Romance Standard Time", "Paris e Madri", "Paris and Madrid"),
    ("W. Europe Standard Time", "Berlim e Roma", "Berlin and Rome"),
    ("South Africa Standard Time", "Joanesburgo", "Johannesburg"),
    ("Russian Standard Time", "Moscou", "Moscow"),
    ("Arabian Standard Time", "Dubai", "Dubai"),
    ("India Standard Time", "Nova Délhi", "New Delhi"),
    ("China Standard Time", "Pequim", "Beijing"),
    ("Tokyo Standard Time", "Tóquio", "Tokyo"),
    ("Korea Standard Time", "Seul", "Seoul"),
    ("AUS Eastern Standard Time", "Sydney", "Sydney"),
    ("New Zealand Standard Time", "Auckland", "Auckland"),
];
const GROUND: Opt = pick("ground", "Fundo", "Background", &[("", "Como os outros", "As the others"), ("none", "Sem fundo", "None"), ("solid", "Sólido", "Solid")]);
const TITLE: Opt = flag("title", "Título", "Title", true);

static CLOCK: [Opt; 7] = [
    pick("zone", "Lugar", "Place", &ZONES),
    pick("hours", "Horas", "Hours", &[("", "Como no anel", "As in the ring"), ("24", "24 horas", "24 hours"), ("12", "12 horas", "12 hours")]),
    flag("seconds", "Segundos", "Seconds", false),
    flag("date", "Data", "Date", true),
    flag("ring", "Anel dos segundos", "Ring of the seconds", false),
    pick("face", "Letra", "Letters", &[("", "Do tema", "Of the theme"), ("text", "Simples", "Plain"), ("mono", "De código", "Of code")]),
    GROUND,
];
static REPOS: [Opt; 3] = [count("show", "Quantos", "How many", 1, 6, 3), TITLE, GROUND];
static PORTS: [Opt; 3] = [count("show", "Quantas", "How many", 1, 10, 4), TITLE, GROUND];
static CLIPS: [Opt; 3] = [count("show", "Quantos", "How many", 1, 8, 3), TITLE, GROUND];
static MACHINE: [Opt; 7] = [
    pick("look", "Aparência", "Look", &[("", "Anéis", "Rings"), ("bars", "Barras", "Bars"), ("graph", "Gráfico", "Graph")]),
    flag("cpu", "Processador", "Processor", true),
    flag("gpu", "Placa de vídeo", "Graphics card", true),
    flag("ram", "Memória", "Memory", true),
    flag("heat", "Temperatura", "Temperature", true),
    TITLE,
    GROUND,
];
static GPU: [Opt; 7] = [
    flag("graph", "Gráfico do uso", "Graph of the use", false),
    flag("heat", "Temperatura", "Temperature", true),
    flag("power", "Energia", "Power", true),
    flag("fan", "Ventoinha", "Fan", true),
    flag("memory", "Memória", "Memory", true),
    TITLE,
    GROUND,
];
static LIBRARY: [Opt; 5] = [
    pick("size", "Capas", "Covers", &[("", "Como nos outros", "As in the others"), ("small", "Pequenas", "Small"), ("medium", "Médias", "Medium"), ("large", "Grandes", "Large")]),
    count("count", "Quantos", "How many", *COUNT.start() as u32, *COUNT.end() as u32, 4),
    flag("only", "Só os fixados", "Only the pinned ones", false),
    TITLE,
    GROUND,
];
static PLAYED: [Opt; 3] = [flag("week", "Tempo da semana", "Time of the week", true), TITLE, GROUND];
static PLAYER: [Opt; 5] = [
    flag("cover", "Capa", "Cover", true),
    flag("visualizer", "Visualizador", "Visualizer", false),
    Opt { key: "bars", pt: "Barras do visualizador", en: "Bars of the visualizer", ask: Ask::Count { from: 12, to: 96, step: 12, or: 48, sign: "" } },
    flag("lyrics", "Letra da música", "Words of the song", false),
    GROUND,
];
/// Of a widget, by its name.
pub fn of(kind: &str) -> &'static [Opt] {
    match kind {
        "clock" => &CLOCK,
        "repos" => &REPOS,
        "ports" => &PORTS,
        "clips-text" => &CLIPS,
        "machine" => &MACHINE,
        "gpu" => &GPU,
        "library" => &LIBRARY,
        "last-session" => &PLAYED,
        "player" => &PLAYER,
        _ => &[],
    }
}
/// Icon and name of a widget.
pub fn title(kind: &str) -> Named {
    match kind {
        "clock" => ("Clock", "Relógio", "Clock"),
        "repos" => ("Route", "Repositórios", "Repositories"),
        "ports" => ("Plug", "Portas em uso", "Ports in use"),
        "clips-text" => ("Clipboard", "Copiados", "Copied"),
        "machine" => ("Cpu", "Este PC", "This PC"),
        "gpu" => ("Gpu", "Placa de vídeo", "Graphics card"),
        "library" => ("Gamepad2", "Continuar jogando", "Keep playing"),
        "last-session" => ("Trophy", "Última sessão", "Last session"),
        "player" => ("Music", "Música", "Music"),
        _ => ("Star", "", ""),
    }
}
/// What may be written there: the value itself, or what the option is without one.
fn right(o: &Opt, v: Option<&Value>) -> Value {
    match o.ask {
        Ask::Flag { or } => v.and_then(Value::as_bool).unwrap_or(or).into(),
        Ask::Pick(l) => v.and_then(Value::as_str).and_then(|s| l.iter().find(|x| x.0 == s)).or(l.first()).map_or("", |x| x.0).into(),
        Ask::Count { from, to, or, .. } => v.and_then(Value::as_f64).map_or(or, |n| (n.round().clamp(0.0, 1e6) as u32).clamp(from, to)).into(),
    }
}
impl Widget {
    /// The value of one of its options, always a good one.
    pub fn value(&self, key: &str) -> Value {
        of(self.name()).iter().find(|o| o.key == key).map_or(Value::Null, |o| right(o, self.props.get(key)))
    }
    pub fn on(&self, key: &str) -> bool {
        self.value(key) == Value::Bool(true)
    }
    pub fn count(&self, key: &str) -> usize {
        self.value(key).as_u64().unwrap_or(0) as usize
    }
    pub fn pick(&self, key: &str) -> &'static str {
        match of(self.name()).iter().find(|o| o.key == key).map(|o| (o, self.value(key))) {
            Some((Opt { ask: Ask::Pick(l), .. }, v)) => l.iter().find(|x| v == x.0).map_or("", |x| x.0),
            _ => "",
        }
    }
    /// What is not an option of it changes nothing.
    pub fn choose(&mut self, key: &str, v: Value) {
        if let Some(o) = of(self.name()).iter().find(|o| o.key == key) {
            self.props.insert(key.into(), right(o, Some(&v)));
        }
    }
}
/// What is next to `v`: the other way of a switch, the next of a list (after the last, the first), a step more or less.
pub fn step(o: &Opt, v: &Value, up: bool) -> Value {
    match o.ask {
        Ask::Flag { or } => (!v.as_bool().unwrap_or(or)).into(),
        Ask::Pick(l) => {
            let n = l.iter().position(|x| *v == x.0).unwrap_or(0);
            l.get((n + if up { 1 } else { l.len().max(1) - 1 }) % l.len().max(1)).map_or("", |x| x.0).into()
        }
        Ask::Count { from, to, step, or, .. } => {
            let n = v.as_u64().map_or(or, |n| n.min(1_000_000) as u32);
            if up { n.saturating_add(step) } else { n.saturating_sub(step) }.clamp(from, to).into()
        }
    }
}
/// The value in words.
pub fn said(o: &Opt, v: &Value, pt: bool) -> String {
    match o.ask {
        Ask::Flag { .. } => match (v == &Value::Bool(true), pt) {
            (true, true) => "Sim",
            (true, false) => "Yes",
            (false, true) => "Não",
            (false, false) => "No",
        }.into(),
        Ask::Pick(l) => l.iter().find(|x| *v == x.0).map_or("", |x| if pt { x.1 } else { x.2 }).into(),
        Ask::Count { sign, .. } => format!("{}{sign}", v.as_u64().unwrap_or(0)),
    }
}

/// What is not a widget and can be chosen all the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Of {
    Ring,
    /// All the widgets at once.
    Widgets,
    Bar,
    Dock,
    Start,
}
static RING: [Opt; 4] = [
    percent("ring", "Tamanho", "Size", 60, 150, 100),
    pick("clock", "Hora no anel", "Hour in the ring", &[("main", "No monitor principal", "On the main monitor"), ("all", "Em todos", "On all"), ("off", "Não mostrar", "Not shown")]),
    flag("half", "Hora de 12 em 12", "Hours of 12", false),
    percent("lines", "Reação ao som", "Answer to the sound", 0, 160, 100),
];
static WIDGETS: [Opt; 2] = [percent("size", "Tamanho de todos", "Size of all", 80, 140, 100), percent("fill", "Fundo de todos", "Background of all", 0, 100, 80)];
static BAR: [Opt; 3] = [percent("size", "Altura", "Height", 80, 150, 100), percent("fill", "Fundo", "Background", 0, 100, 70), flag("main", "Só no monitor principal", "Only on the main monitor", false)];
static SINGLE: [Opt; 5] = [BAR[0], BAR[1], BAR[2], pick("edge", "Lado", "Side", &[("bottom", "Embaixo", "At the bottom"), ("top", "Em cima", "At the top")]), flag("middle", "Programas no meio", "Programs in the middle", false)];
static DOCK: [Opt; 6] = [
    pick("edge", "Lado", "Side", &[("bottom", "Embaixo", "At the bottom"), ("left", "Esquerda", "Left"), ("right", "Direita", "Right")]),
    percent("size", "Tamanho", "Size", 65, 140, 100),
    percent("grow", "Crescer com o mouse", "Grow under the mouse", 100, 180, 140),
    percent("fill", "Fundo", "Background", 0, 100, 80),
    flag("hides", "Esconder", "Hide", false),
    flag("all", "Em todos os monitores", "On every monitor", false),
];
static START: [Opt; 2] = [count("columns", "Programas por linha", "Programs in a line", *custom::COLUMNS.start(), *custom::COLUMNS.end(), 6), count("lines", "Linhas", "Lines", *custom::LINES_OF.start(), *custom::LINES_OF.end(), 4)];
pub fn of_desk(w: Of, c: &Config) -> &'static [Opt] {
    match w {
        Of::Ring => &RING,
        Of::Widgets => &WIDGETS,
        Of::Bar if c.bars == Layout::Single => &SINGLE,
        Of::Bar => &BAR,
        Of::Dock => &DOCK,
        Of::Start => &START,
    }
}
/// `theme`: the bars and the dock of the theme, for what nobody chose.
pub fn read(w: Of, key: &str, c: &Config, theme: &[Surface]) -> Value {
    let u = &c.custom;
    let all = u.surfaces(c.bars, theme);
    let kind = if w == Of::Dock { Kind::Dock } else { Kind::Bar };
    let s = all.iter().find(|s| s.kind == kind);
    let hundred = |v: f32| Value::from((v * 100.0).round().clamp(0.0, 1000.0) as u32);
    let fill = || hundred(s.and_then(|s| crate::shell::fill(&s.fill)).map_or(0.8, |f| f.1));
    let edge = || Value::from(match s.map(|s| s.edge) {
        Some(Edge::Top) => "top",
        Some(Edge::Left) => "left",
        Some(Edge::Right) => "right",
        _ => "bottom",
    });
    match (w, key) {
        (Of::Ring, "ring") => hundred(u.ring),
        (Of::Ring, "clock") => match u.clock { Clock::Main => "main", Clock::All => "all", Clock::Off => "off" }.into(),
        (Of::Ring, "half") => u.half_day.into(),
        (Of::Ring, "lines") => hundred(u.lines),
        (Of::Widgets, "size") => hundred(u.widget_size),
        (Of::Widgets, "fill") => hundred(u.widget_fill.unwrap_or(0.82)),
        (Of::Bar, "size") => hundred(u.bar_size),
        (Of::Bar | Of::Dock, "fill") => fill(),
        (Of::Bar, "main") => u.bar_main.into(),
        (Of::Bar | Of::Dock, "edge") => edge(),
        (Of::Bar, "middle") => u.bar_center.into(),
        (Of::Dock, "size") => hundred(u.dock_size),
        (Of::Dock, "grow") => hundred(s.map_or(1.0, |s| s.magnify.to)),
        (Of::Dock, "hides") => c.dock_hides.into(),
        (Of::Dock, "all") => u.dock_all.into(),
        (Of::Start, "columns") => u.start_size()[0].into(),
        (Of::Start, "lines") => u.start_size()[1].into(),
        _ => Value::Null,
    }
}
pub fn write(w: Of, key: &str, c: &mut Config, v: &Value) {
    let Some(o) = of_desk(w, c).iter().find(|o| o.key == key) else { return };
    let v = right(o, Some(v));
    let (yes, text, n) = (v == Value::Bool(true), v.as_str().unwrap_or_default(), v.as_u64().unwrap_or(0) as u32);
    let part = n as f32 / 100.0;
    let u = &mut c.custom;
    match (w, key) {
        (Of::Ring, "ring") => u.ring = part,
        (Of::Ring, "clock") => u.clock = match text { "all" => Clock::All, "off" => Clock::Off, _ => Clock::Main },
        (Of::Ring, "half") => u.half_day = yes,
        (Of::Ring, "lines") => u.lines = part,
        (Of::Widgets, "size") => u.widget_size = part,
        (Of::Widgets, "fill") => u.widget_fill = Some(part),
        (Of::Bar, "size") => u.bar_size = part,
        (Of::Bar, "fill") => u.bar_fill = Some(part),
        (Of::Bar, "main") => u.bar_main = yes,
        (Of::Bar, "edge") => u.bar_top = text == "top",
        (Of::Bar, "middle") => {
            u.bar_center = yes;
            // an order made by hand would win over it
            u.unorder("single");
        }
        (Of::Dock, "edge") => u.dock_side = Some(match text { "left" => Edge::Left, "right" => Edge::Right, _ => Edge::Bottom }),
        (Of::Dock, "size") => u.dock_size = part,
        (Of::Dock, "grow") => u.dock_grow = Some(part),
        (Of::Dock, "fill") => u.dock_fill = Some(part),
        (Of::Dock, "hides") => c.dock_hides = yes,
        (Of::Dock, "all") => u.dock_all = yes,
        (Of::Start, "columns") => u.start_size = Some([n, u.start_size()[1]]),
        (Of::Start, "lines") => u.start_size = Some([u.start_size()[0], n]),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::WIDGETS as KINDS;
    use crate::theme::Theme;
    #[test]
    fn every_widget_has_options_that_go_around() {
        for k in KINDS {
            let mut w = Widget::plain(k);
            assert!(!of(k).is_empty() && !title(k).1.is_empty(), "{k}");
            for o in of(k) {
                let first = w.value(o.key);
                w.choose(o.key, step(o, &first, true));
                assert_ne!(w.value(o.key), first, "{k} {}", o.key);
                assert!(!said(o, &first, true).is_empty() && !said(o, &first, false).is_empty(), "{k} {}", o.key);
                w.choose(o.key, step(o, &w.value(o.key), false));
                assert_eq!(w.value(o.key), first, "{k} {}", o.key);
            }
            w.choose("nothing", true.into());
            assert!(!w.props.contains_key("nothing"));
        }
    }
    #[test]
    fn a_wrong_value_is_as_none() {
        let mut w = Widget::plain("machine");
        w.props.extend([("look".to_string(), "hologram".into()), ("cpu".to_string(), 7.into())]);
        assert_eq!((w.pick("look"), w.on("cpu")), ("", true));
        let mut w = Widget::plain("repos");
        for (v, n) in [(Value::from(99), 6), (Value::from(-4), 1), (Value::from("x"), 3), (Value::from(2.4), 2)] {
            w.props.insert("show".into(), v);
            assert_eq!(w.count("show"), n);
        }
    }
    #[test]
    fn what_is_written_is_read_again() {
        let t = Theme::read(include_str!("../../themes/pokeralho.eclipse/darkhub-theme.json")).unwrap();
        for bars in [Layout::Theme, Layout::Single] {
            for w in [Of::Ring, Of::Widgets, Of::Bar, Of::Dock, Of::Start] {
                let mut c = Config { bars, ..Default::default() };
                if w == Of::Dock && bars == Layout::Single {
                    continue;
                }
                for o in of_desk(w, &c) {
                    for up in [false, true] {
                        let to = step(o, &read(w, o.key, &c, &t.surfaces), up);
                        write(w, o.key, &mut c, &to);
                        assert_eq!(read(w, o.key, &c, &t.surfaces), to, "{w:?} {}", o.key);
                    }
                }
            }
        }
    }
}
