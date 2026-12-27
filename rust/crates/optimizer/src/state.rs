//! What the page shows for the state of a tweak, the numbers of areas and profiles, and what "turn on the missing ones" takes.
//! Nothing here reads or changes the system, except `detail`, which reads.
use crate::about::{self, Area, Kind, kind};
use crate::catalog::{Catalog, Item, Profile};
use crate::engine::{Engine, Setting, State, Status, Val};
use crate::{win, work::PLANS};
use dh_core::i18n::I18n;
use std::collections::HashMap;

/// By id; an item that is not in it was not read yet.
pub type All = HashMap<String, Status>;

/// What stands at the right end of the line of a tweak.
#[derive(Clone, PartialEq, Debug)]
pub enum Control {
    /// Runs once: a button.
    Run,
    /// Still being read.
    Reading,
    /// Plainly off, or on by DarkHub. Only then a switch tells the truth.
    Switch(bool),
    /// DarkHub had turned it on and something else changed it back.
    Changed,
    /// Some of it is on: how many, of how many.
    Partly(usize, usize),
    /// On because another tweak that is on sets all of this.
    Through(String),
    /// On, but not by DarkHub. True: the values of a standard Windows are known, so it can go back to them.
    Already(bool),
    /// Could not be read, and why.
    Unknown(String),
    /// Not for this PC.
    Absent,
}

pub fn control(item: &Item, s: Option<&Status>) -> Control {
    if item.action {
        return Control::Run;
    }
    let Some(s) = s else { return Control::Reading };
    match &s.state {
        State::Action => Control::Run,
        State::Unknown(e) if e.is_empty() => Control::Reading,
        State::Unknown(e) => Control::Unknown(e.clone()),
        State::Absent => Control::Absent,
        State::Partial(on, of) => Control::Partly(*on, *of),
        State::Off if s.ours => Control::Changed,
        State::Off => Control::Switch(false),
        State::On if s.ours => Control::Switch(true),
        State::On => s.by.as_ref().map_or(Control::Already(s.usual), |o| Control::Through(o.clone())),
    }
}

/// The id that holds a tweak which is on through itself: the same one, listed only as the whole of another. Its line turns it off.
pub fn twin<'a>(item: &Item, c: &'a Control) -> Option<&'a str> {
    let Control::Through(o) = c else { return None };
    (about::of(o)?.name == about::of(&item.id)?.name).then_some(o)
}

/// What can be done about a state that a switch cannot tell.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Button {
    Run,
    /// Turns on what is missing, or all of it again.
    On,
    Undo,
    /// The values of a standard Windows.
    Reset,
    /// Reads it again.
    Again,
}

/// The buttons of a state, from left to right. The switch is one by itself, and what is on through another tweak is changed there.
pub fn buttons(c: &Control) -> &'static [Button] {
    match c {
        Control::Run => &[Button::Run],
        Control::Changed | Control::Partly(..) => &[Button::Undo, Button::On],
        Control::Already(true) => &[Button::Reset],
        Control::Unknown(_) => &[Button::Again],
        Control::Reading | Control::Switch(_) | Control::Through(_) | Control::Already(false) | Control::Absent => &[],
    }
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Count {
    /// On, whoever turned it on.
    pub on: usize,
    /// The ones that apply to this PC, without those that Windows did not let DarkHub read.
    pub of: usize,
    /// Of these, still being read.
    pub unread: usize,
    /// The ones that could not be read, which are lines too.
    pub lost: usize,
}
impl Count {
    pub fn share(self) -> f32 {
        if self.of == 0 { 0.0 } else { self.on as f32 / self.of as f32 }
    }
    /// Nothing known yet.
    pub fn blank(self) -> bool {
        self.unread == self.of
    }
    pub fn text(self, t: &I18n) -> String {
        let s = format!("{} {} {} {}", self.on, t.tx("de", "of"), self.of, t.tx("ligados", "on"));
        match self.lost {
            0 => s,
            1 => s + t.tx(", 1 não lido", ", 1 not read"),
            n => format!("{s}, {n} {}", t.tx("não lidos", "not read")),
        }
    }
}

/// As many as there are lines with a state: what runs once has none, and the power plans are one choice with a line of its own.
pub fn count<'a>(items: impl Iterator<Item = &'a Item>, all: &All) -> Count {
    let mut c = Count::default();
    for i in items.filter(|i| !i.action && !is_plan(&i.id)) {
        let state = all.get(&i.id).map(|s| &s.state);
        if state == Some(&State::Absent) {
            continue;
        }
        if matches!(state, Some(State::Unknown(e)) if !e.is_empty()) {
            c.lost += 1;
            continue;
        }
        c.of += 1;
        c.on += usize::from(state == Some(&State::On));
        c.unread += usize::from(control(i, all.get(&i.id)) == Control::Reading);
    }
    c
}

pub fn is_plan(id: &str) -> bool {
    PLANS.contains(&id) || id == "optimizer:powerPlanRestore"
}

pub fn in_area(cat: &'static Catalog, area: Area) -> impl Iterator<Item = &'static Item> {
    cat.listed().filter(move |i| about::of(&i.id).is_some_and(|a| a.area == area))
}

pub fn essentials<'a>(cat: &'static Catalog, area: Option<Area>, t: &'a I18n) -> impl Iterator<Item = &'static Item> + 'a {
    cat.listed().filter(move |i| kind(i, t) == Kind::Essential && !is_plan(&i.id) && about::of(&i.id).is_some_and(|a| area.is_none_or(|x| x == a.area)))
}

pub fn of_profile(cat: &'static Catalog, p: &'static Profile) -> impl Iterator<Item = &'static Item> {
    p.items.iter().filter_map(|id| cat.get(id))
}

/// Off or only partly on, and known: what can still be turned on.
pub fn missing(i: &Item, all: &All) -> bool {
    !i.action && matches!(all.get(&i.id).map(|s| &s.state), Some(State::Off | State::Partial(..)))
}

/// One setting of a tweak in words.
#[derive(Clone, PartialEq, Debug)]
pub struct Line {
    pub what: String,
    /// The registry key; empty for what has no place.
    pub place: String,
    pub from: String,
    pub to: String,
}

/// What a tweak sets: for one that DarkHub applied, what was there before and what is there by it; for the others, what is there
/// now and what it would become. Reads the system: never from `show`.
pub fn detail(e: &Engine, owner: &str, t: &I18n) -> Vec<Line> {
    let mut rows: Vec<(Setting, Option<Val>, Val)> = e.records(owner);
    if rows.is_empty() && let Some(item) = e.cat.get(owner) {
        let wants = e.cat.wants(item, &e.sys.facts(), &*e.sys);
        // these take seconds, and their value says little
        let on: Vec<Setting> = wants.iter().map(|w| w.on.clone()).collect();
        let quick: Vec<Setting> = on.iter().filter(|s| !win::slow(s)).cloned().collect();
        let now: HashMap<Setting, _> = quick.iter().cloned().zip(e.sys.read(&quick)).collect();
        rows = wants.into_iter().filter_map(|w| match now.get(&w.on) {
            Some(Ok(None)) if matches!(w.on, Setting::Piece(_)) => None, // not on this PC
            Some(Ok(v)) => Some((w.on, v.clone(), w.to)),
            _ => Some((w.on, w.usual.flatten(), w.to)),
        }).collect();
    }
    let mut lines: Vec<Line> = rows.iter().map(|(on, from, to)| {
        let (what, place) = say(on, t);
        Line { what, place, from: value(on, from.as_ref(), t), to: value(on, Some(to), t) }
    }).collect();
    let more: Vec<String> = lines.iter().map(|l| lines.iter().find(|o| o.what == l.what && o.place != l.place).map_or(String::new(), |o| format!(" ({})", apart(&l.place, &o.place, t)))).collect();
    for (l, more) in lines.iter_mut().zip(more) {
        l.what += &more;
    }
    lines
}

/// Two settings with one name: what tells the first from the other, whose it is or the last part of its place that differs.
fn apart<'a>(place: &'a str, other: &str, t: &'a I18n) -> &'a str {
    match place.split('\\').next() {
        Some(root) if root.starts_with("HK") && !other.starts_with(&format!("{root}\\")) => match root {
            "HKCU" => t.tx("este usuário", "this user"),
            "HKU" => t.tx("tela de entrada", "sign-in screen"),
            _ => t.tx("todo o PC", "the whole PC"),
        },
        _ => place.rsplit('\\').zip(other.rsplit('\\')).find(|(a, b)| a != b).map_or(place, |p| p.0),
    }
}

const SERVICES: &str = r"HKLM\SYSTEM\CurrentControlSet\Services\";

/// A setting in words, and where it is.
fn say(on: &Setting, t: &I18n) -> (String, String) {
    let two = |a: &str, b: &str| (format!("{a} {b}"), String::new());
    match on {
        Setting::Reg { key, name } => match key.strip_prefix(SERVICES).filter(|_| name == "Start") {
            Some(s) => two(t.tx("Serviço", "Service"), s),
            None => (if name.is_empty() { t.tx("(padrão)", "(default)").into() } else { name.clone() }, key.clone()),
        },
        Setting::Piece(p) => {
            let (kind, rest) = p.split_once(':').unwrap_or((p, ""));
            match kind {
                "power" => (t.tx("Plano de energia ativo", "Active power plan").into(), String::new()),
                "cpu" => two(t.tx("Núcleos acordados,", "Cores awake,"), if rest.ends_with("CPMINCORES") { t.tx("mínimo em %", "minimum in %") } else { t.tx("máximo em %", "maximum in %") }),
                "service" => two(t.tx("Serviço", "Service"), rest),
                "task" => (format!("{} {}", t.tx("Tarefa", "Task"), rest.rsplit('\\').next().unwrap_or(rest)), rest.into()),
                "bcd" => two(t.tx("Inicialização do Windows:", "Windows startup:"), rest),
                "tcp" => two("TCP:", rest),
                "capability" | "feature" => two(t.tx("Recurso do Windows", "Windows feature"), rest),
                "deny" | "denydir" => (t.tx("Acesso à pasta ou ao arquivo", "Access to the folder or file").into(), rest.into()),
                "eee" => (t.tx("Economia de energia da placa de rede", "Power saving of the network card").into(), String::new()),
                "nic" => two(t.tx("Economia da placa de rede:", "Power saving of the network card:"), rest.rsplit(':').next().unwrap_or(rest)),
                "dns" => (t.tx("Servidores DNS da conexão", "DNS servers of the connection").into(), String::new()),
                "qos" => (t.tx("Prioridade de rede do jogo", "Network priority of the game").into(), String::new()),
                "reservedstorage" => (t.tx("Espaço reservado", "Reserved space").into(), String::new()),
                "hibernate" => (t.tx("Hibernação", "Hibernation").into(), String::new()),
                "lastaccess" => (t.tx("Data do último acesso de cada arquivo (NTFS)", "Last access date of each file (NTFS)").into(), String::new()),
                _ => (p.clone(), String::new()),
            }
        }
    }
}

/// The start type of a service.
fn start(n: &str, t: &I18n) -> Option<String> {
    let (n, late) = n.split_once('|').map_or((n, false), |(n, r)| (n, r.starts_with('1')));
    Some(match n {
        "2" if late => t.tx("automático, atrasado", "automatic, delayed"),
        "2" => t.tx("automático", "automatic"),
        "3" => t.tx("manual", "manual"),
        "4" => t.tx("desativado", "disabled"),
        _ => return None,
    }.into())
}

fn value(on: &Setting, v: Option<&Val>, t: &I18n) -> String {
    let service = matches!(on, Setting::Reg { key, name } if name == "Start" && key.starts_with(SERVICES)) || matches!(on, Setting::Piece(p) if p.starts_with("service:"));
    let raw = match v {
        None => return t.tx("sem valor", "no value").into(),
        Some(Val::Text(s)) => s.clone(),
        Some(Val::Reg { kind: 4, data }) if data.len() == 4 => u32::from_le_bytes([data[0], data[1], data[2], data[3]]).to_string(),
        Some(Val::Reg { kind: 1 | 2, data }) => String::from_utf16_lossy(&data.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect::<Vec<_>>()).trim_end_matches('\0').into(),
        Some(Val::Reg { data, .. }) => data.iter().take(16).map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" "),
    };
    if service && let Some(s) = start(&raw, t) {
        return s;
    }
    let Setting::Piece(p) = on else { return if raw.is_empty() { t.tx("vazio", "empty").into() } else { raw } };
    let (yes, no) = (t.tx("ligado", "on"), t.tx("desligado", "off"));
    match (p.split(':').next().unwrap_or(p), raw.as_str()) {
        ("power", "high") => t.tx("Alto desempenho", "High performance").into(),
        ("power", "ultimate") => t.tx("Desempenho máximo", "Ultimate performance").into(),
        ("power", "balanced") => t.tx("Equilibrado", "Balanced").into(),
        ("power", s) => win::plan_text(s),
        ("task" | "tcp", "on" | "enabled") | ("hibernate", "" | "1") | ("feature" | "reservedstorage", "Enabled") | ("eee" | "nic", "1") => yes.into(),
        ("task" | "tcp", "off" | "disabled") | ("hibernate", "0") | ("feature" | "reservedstorage", "Disabled") | ("eee" | "nic", "0") => no.into(),
        ("lastaccess", s) => if s.parse::<u32>().is_ok_and(|v| v & 1 == 1) { t.tx("não gravada", "not recorded") } else { t.tx("gravada", "recorded") }.into(),
        ("capability", s) => if s == "Installed" { t.tx("instalado", "installed") } else { t.tx("fora do PC", "not on the PC") }.into(),
        ("deny" | "denydir", "denied") => t.tx("bloqueado", "blocked").into(),
        ("deny" | "denydir", _) => t.tx("liberado", "allowed").into(),
        ("dns", "auto") => t.tx("automático", "automatic").into(),
        ("bcd" | "qos", "") => t.tx("sem valor", "no value").into(),
        _ => raw,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::catalog;
    use crate::engine::tests::{Dir, Fake, prepare};
    use dh_core::i18n::Lang;

    fn st(state: State, ours: bool) -> Status {
        Status { state, ours, by: None, usual: false }
    }

    /// Every kind of item of the catalogue with every state it can have: a switch only where a switch tells the truth.
    #[test]
    fn each_state_has_its_control() {
        for i in catalog().listed() {
            if i.action {
                assert_eq!([None, Some(&st(State::Action, false)), Some(&st(State::On, true))].map(|s| control(i, s)), [Control::Run, Control::Run, Control::Run], "{}", i.id);
                continue;
            }
            let is = |s: Status| control(i, Some(&s));
            assert_eq!(control(i, None), Control::Reading);
            assert_eq!(is(st(State::Unknown(String::new()), false)), Control::Reading);
            assert_eq!(is(st(State::Unknown("no".into()), true)), Control::Unknown("no".into()));
            assert_eq!((is(st(State::Off, false)), is(st(State::On, true))), (Control::Switch(false), Control::Switch(true)));
            assert_eq!(is(st(State::Off, true)), Control::Changed);
            assert_eq!(is(st(State::Partial(1, 3), true)), Control::Partly(1, 3));
            assert_eq!(is(st(State::On, false)), Control::Already(false));
            assert_eq!(is(Status { usual: true, ..st(State::On, false) }), Control::Already(true));
            assert_eq!(is(Status { by: Some("x".into()), usual: true, ..st(State::On, false) }), Control::Through("x".into()));
            assert_eq!(is(st(State::Absent, true)), Control::Absent);
        }
    }

    /// Nothing without a way out, and none where it would do nothing or undo what is not DarkHub's.
    #[test]
    fn each_control_has_its_buttons() {
        use Button::*;
        let l = [Control::Run, Control::Changed, Control::Partly(1, 2), Control::Already(true), Control::Already(false), Control::Unknown("x".into()), Control::Through("x".into()), Control::Reading, Control::Absent, Control::Switch(true), Control::Switch(false)];
        assert_eq!(l.map(|c| buttons(&c)), [&[Run][..], &[Undo, On], &[Undo, On], &[Reset], &[], &[Again], &[], &[], &[], &[], &[]]);
    }

    #[test]
    fn a_tweak_held_under_its_other_id_is_turned_off_on_its_own_line() {
        let i = catalog().get("optimizer:taskbarEndTask").unwrap();
        let through = |o: &str| Control::Through(o.into());
        assert_eq!(twin(i, &through("tweak:taskbarEndTask")), Some("tweak:taskbarEndTask"));
        assert_eq!((twin(i, &through("optimizer:taskbarTweaks")), twin(i, &Control::Switch(true))), (None, None));
    }

    /// The same with the states the engine itself gives, for every tweak: off, on by DarkHub, changed by somebody else, undone,
    /// and on without DarkHub.
    #[test]
    fn the_engine_and_the_controls_agree() {
        let mut seen = 0;
        for i in catalog().listed().filter(|i| !i.action) {
            let dir = Dir::new("controls");
            let f = Fake::new(26100);
            let now = |e: &Engine| control(i, e.status_of(&i.id).as_ref());
            if !i.services.is_empty() || catalog().wants(i, &f.facts, &f).iter().all(|w| matches!(w.on, Setting::Piece(_))) {
                assert!(matches!(now(&dir.engine(&f)), Control::Absent), "{}: a PC without any of it", i.id);
            }
            prepare(&f, i, 0);
            let e = dir.engine(&f);
            if catalog().wants(i, &f.facts, &f).is_empty() {
                assert_eq!(now(&e), Control::Absent, "{}", i.id);
                continue;
            }
            assert_eq!(now(&e), Control::Switch(false), "{}", i.id);
            let before = f.w.lock().unwrap().clone();
            e.apply(&i.id).unwrap();
            assert_eq!(now(&e), Control::Switch(true), "{}", i.id);
            let on = std::mem::replace(&mut *f.w.lock().unwrap(), before);
            // one of its values may have been the usual one before
            assert!(matches!(now(&e), Control::Changed | Control::Partly(..)), "{}: {:?}", i.id, now(&e));
            e.undo(&i.id).unwrap();
            assert_eq!(now(&e), Control::Switch(false), "{}", i.id);
            *f.w.lock().unwrap() = on; // as if the person had done it by hand
            if i.leftover {
                assert_eq!(now(&e), Control::Absent, "{}: gone", i.id);
                continue;
            }
            assert!(matches!(now(&e), Control::Already(_)), "{}: {:?}", i.id, now(&e));
            seen += 1;
        }
        assert!(seen > 90, "{seen}");
    }

    #[test]
    fn areas_and_profiles_count_what_applies() {
        let t = I18n::new(Lang::Pt);
        let cat = catalog();
        let mut all: All = cat.listed().filter(|i| !i.action).map(|i| (i.id.clone(), st(State::Off, false))).collect();
        let of = |area, all: &All| count(in_area(cat, area), all);
        // clearing the DNS runs once
        assert_eq!(of(Area::Network, &all), Count { on: 0, of: 6, unread: 0, lost: 0 });
        all.insert("tweak:disableIPv6".into(), st(State::On, true));
        assert_eq!((of(Area::Network, &all).on, of(Area::Network, &all).of), (1, 6));
        all.insert("tweak:disableTeredo".into(), st(State::Absent, false));
        all.remove("optimizer:networkExtreme");
        all.insert("optimizer:advancedNetwork".into(), st(State::Unknown("x".into()), false));
        // one is on, one is not for this PC, one is still being read and one could not be read
        assert_eq!(of(Area::Network, &all), Count { on: 1, of: 4, unread: 1, lost: 1 });
        assert_eq!(of(Area::Network, &all).text(&t), "1 de 4 ligados, 1 não lido");
        // the plans are one choice of their own
        assert_eq!(in_area(cat, Area::Energy).count(), 9);
        assert_eq!(of(Area::Energy, &all).of, 5);
        assert!(count(in_area(cat, Area::Games), &All::new()).blank() && Count::default().share() == 0.0);
        // every tweak counts once in all areas together
        let whole = Area::ALL.iter().map(|a| in_area(cat, *a).count()).sum::<usize>();
        assert_eq!(whole, cat.listed().count());
        // cleaning and flushing are not something that is on
        let safe = &cat.profiles[0];
        assert_eq!((safe.items.len(), count(of_profile(cat, safe), &all).of), (7, 4));
    }

    #[test]
    fn what_is_missing_is_known_to_be_off() {
        let t = I18n::new(Lang::En);
        let cat = catalog();
        let all: All = cat.listed().map(|i| (i.id.clone(), st(State::Off, false))).collect();
        let whole = essentials(cat, None, &t).filter(|i| missing(i, &all)).count();
        assert_eq!(whole, Area::ALL.iter().map(|a| essentials(cat, Some(*a), &t).count()).sum::<usize>());
        assert_eq!(essentials(cat, None, &t).filter(|i| missing(i, &All::new())).count(), 0, "nothing is turned on blind");
        let i = cat.get("tweak:longPaths").unwrap();
        for (s, yes) in [(State::Off, true), (State::Partial(1, 2), true), (State::On, false), (State::Absent, false), (State::Unknown("x".into()), false)] {
            assert_eq!(missing(i, &All::from([(i.id.clone(), st(s.clone(), true))])), yes, "{s:?}");
        }
        assert!(!missing(cat.get("optimizer:cleanTemp").unwrap(), &all), "it runs once");
    }

    #[test]
    fn settings_in_words() {
        let t = I18n::new(Lang::En);
        let reg = |k: &str, n: &str| Setting::Reg { key: k.into(), name: n.into() };
        let word = |v: u32| Val::Reg { kind: 4, data: v.to_le_bytes().into() };
        let x = reg(r"HKCU\A", "b");
        assert_eq!(value(&x, Some(&word(257)), &t), "257");
        assert_eq!(value(&x, Some(&Val::Reg { kind: 1, data: vec![b'a', 0, 0, 0] }), &t), "a");
        assert_eq!(value(&x, None, &t), "no value");
        assert_eq!(say(&x, &t), ("b".into(), r"HKCU\A".into()));
        let s = reg(&format!("{SERVICES}Fax"), "Start");
        assert_eq!((say(&s, &t).0, value(&s, Some(&word(4)), &t)), ("Service Fax".into(), "disabled".into()));
        let p = |p: &str, v: &str| value(&Setting::Piece(p.into()), Some(&Val::Text(v.into())), &t);
        assert_eq!([p("service:X", "2|1|run"), p("task:\\a\\b", "off"), p("hibernate", ""), p("dns:x", "auto"), p("tcp:rsc", "enabled"), p("bcd:x", "")], ["automatic, delayed", "off", "on", "automatic", "on", "no value"]);
        assert_eq!(say(&Setting::Piece(r"task:\Microsoft\Windows\Q\Do it".into()), &t).0, "Task Do it");
    }

    /// Before it is on: what would change. After: what was there.
    #[test]
    fn details_of_a_tweak() {
        let t = I18n::new(Lang::En);
        let dir = Dir::new("detail");
        let f = Fake::new(26100);
        let e = dir.engine(&f);
        let id = "tweak:showFileExtensions";
        let before = detail(&e, id, &t);
        assert_eq!((before.len(), before[0].what.as_str(), before[0].from.as_str(), before[0].to.as_str()), (1, "HideFileExt", "no value", "0"));
        e.apply(id).unwrap();
        assert_eq!(detail(&e, id, &t), before);
        assert!(detail(&e, "nothing", &t).is_empty());
        // one name in two places: no two lines of a tweak read the same
        let names = |id: &str| detail(&e, id, &t).into_iter().map(|l| l.what).collect::<Vec<_>>();
        let edge = names("tweak:edgeOptimizations");
        assert!(edge.contains(&"BackgroundModeEnabled (this user)".into()) && edge.contains(&"BackgroundModeEnabled (the whole PC)".into()), "{edge:?}");
        for i in catalog().listed() {
            let all = names(&i.id);
            assert_eq!(all.iter().collect::<std::collections::HashSet<_>>().len(), all.len(), "{}: {all:?}", i.id);
        }
    }
}
