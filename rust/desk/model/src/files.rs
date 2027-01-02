//! What the page and the engine tell each other, in files with one writer each: the page writes `Config`, the engine writes `State`.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// The class of the window of the guard: how the page finds it, also from an administrator.
pub const GUARD: &str = "DarkHubDeskGuard";
/// The class of the window of the bars. It carries `KEYS`, a number: 1 when the Windows key is for our menu, 2 when Win+E is for our
/// explorer, 4 when a window has the whole screen, 8 when Alt+Tab is for our panel. Who hears the keys in its place tells it with `WM_APP + START`: 0 is the menu, 1 the explorer, and a key itself is that one with the Windows key.
pub const SHELL: &str = "DarkHubDeskShell";
pub const KEYS: &str = "DarkHubKeys";
pub const START: u32 = 13;
/// `WM_APP + n` for that window. None of them carries anything: what to do is always in the files.
pub const RELOAD: u32 = 1;
pub const TEST: u32 = 2;
/// The bar of Windows comes back and the choice is kept: the shortcut, and the menu of our bar.
pub const BARS: u32 = 3;
/// Something took a monitor or left it: worth a look before the next second.
pub const LOOK: u32 = 4;
/// The desktop is to be edited: the button of the page.
pub const EDIT: u32 = 5;
/// `DarkHub.exe --desk <order>`: what our menus ask it. `page.<tool>` opens a page, `flip.<tool>` turns on or off what works
/// in the background, and `Play::order` opens a game. No address of a site gets here.
pub const ORDER: &str = "--desk";
/// Written by DarkHub: what works in the background now.
pub const HUB: &str = "hub.json";
/// The set of widgets on the desktop, and the ones of it that had no place. Written by the shell.
pub const OUT: &str = "out.json";
/// The name of the engine, beside DarkHub.exe.
pub const EXE: &str = "DarkHubDesk.exe";
/// Its line in the Run list of the person.
pub const RUN: &str = "DarkHub Desk";
/// In the data folder of DarkHub.
pub const CONFIG: &str = "desk.json";
/// Folder of the engine there: its state, what it owes Windows, videos and pictures it made.
pub const DIR: &str = "desk";
pub const STATE: &str = "state.json";
/// Themes that ship with DarkHub, by the path in the repository.
pub const THEMES: &str = "rust/desk/themes";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    #[default]
    Auto,
    Live,
    Baked,
    Still,
}
/// What the graphics card can do, measured with the drawing itself: its name and its memory say little of an old or a shared one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Power {
    /// No driver of a graphics card: the processor would draw everything.
    pub soft: bool,
    /// Milliseconds of the card for one picture of the wallpaper on all the monitors.
    pub ms: f32,
}
impl Power {
    /// Everything that moves goes in the light pace.
    pub fn weak(self) -> bool {
        self.soft || self.ms > 0.8
    }
    /// Two measures are never the same: only another card or other monitors are news.
    pub fn like(self, b: Self) -> bool {
        self.soft == b.soft && (self.ms.max(b.ms) < 0.4 || self.ms < b.ms * 1.6 && b.ms < self.ms * 1.6)
    }
    /// Pictures a second with sound and in silence that take less than a tenth and a thirtieth of the card. None: not even four.
    pub fn takes(self, (fps, rest): (u32, u32)) -> Option<(u32, u32)> {
        let ms = self.ms.max(0.001);
        let slow = rest.min((1000.0 / 30.0 / ms) as u32);
        (!self.soft && slow >= 4).then(|| (fps.min((100.0 / ms) as u32).max(slow), slow))
    }
}
/// How many pictures a second the desktop draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Pace {
    Light,
    #[default]
    Auto,
    Smooth,
}
impl Pace {
    /// With sound and in silence, from what the theme asks for.
    pub fn of(self, fps: u32, rest: u32) -> (u32, u32) {
        match self {
            Self::Light => (fps.min(30), rest.min(8)),
            Self::Auto => (fps, rest),
            Self::Smooth => (fps.max(60), rest.max(30)),
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub dark: bool,
    pub accent: bool,
    pub cursors: bool,
    pub sounds: bool,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Corners {
    /// As Windows does it.
    Windows,
    #[default]
    Round,
    Small,
    Square,
}
/// The line around a window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Border {
    Windows,
    Hidden,
    /// The dark line of the theme.
    #[default]
    Quiet,
    /// The same, and a part of its light on the window in use.
    Lit,
}
/// The windows of the other programs (Windows 11).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Frames {
    pub on: bool,
    pub corners: Corners,
    pub border: Border,
    /// The title bars that Windows draws have the colour of the theme.
    pub title: bool,
    /// Programs left as they are, by the name of their file.
    pub except: Vec<String>,
}
impl Default for Frames {
    fn default() -> Self {
        Self { on: true, corners: Default::default(), border: Default::default(), title: true, except: vec![] }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub on: bool,
    /// The person asked for it with Windows. How Windows does it is another matter (`dh_desk::engine`).
    pub startup: bool,
    pub theme: String,
    /// One of the tones of the theme; empty for its own colours.
    pub tone: String,
    /// A video of the person in place of the drawing of the theme.
    pub video: Option<PathBuf>,
    /// The last video of their own files, to go back to it without looking for it again.
    pub own: Option<PathBuf>,
    pub mode: Mode,
    /// Goes on moving without the charger.
    pub battery: bool,
    /// The drawing answers to the sound of the PC.
    pub music: bool,
    pub look: Look,
    pub frames: Frames,
    /// Folders open in the explorer of DarkHub, from the dock and from our Start menu.
    pub files: bool,
    /// Our menu on the right button of the desktop.
    pub menu: bool,
    /// What the person changed over the theme.
    pub custom: crate::custom::Custom,
    pub pace: Pace,
    /// A game gets all of the video memory: the picture ends with it and opens again after it.
    pub free: bool,
    /// What the menu of the games turns on with a game.
    pub play: Play,
    pub bars: crate::shell::Layout,
    /// Our Start menu, on the button and on the Windows key.
    pub start: bool,
    /// Our Alt+Tab.
    pub switcher: bool,
    /// The dock leaves when a window touches it, and comes back with the mouse at the edge.
    pub dock_hides: bool,
    /// The icons of programs in the colours of the theme.
    pub tinted: bool,
    pub widgets: bool,
    /// The icons of the desktop stay while there are widgets.
    pub icons: bool,
    /// Folders where projects are, for the widget of repositories. Empty: the usual places.
    pub projects: Vec<PathBuf>,
}
impl Default for Config {
    fn default() -> Self {
        Self { on: false, menu: true, custom: Default::default(), pace: Pace::Auto, free: false, play: Play::default(), startup: false, theme: "pokeralho.eclipse".into(), tone: String::new(), start: true, switcher: true, video: None, own: None, mode: Mode::Auto, battery: false, music: true, look: Look { dark: true, accent: true, cursors: true, sounds: false }, frames: Default::default(), files: true, bars: Default::default(), dock_hides: false, tinted: true, widgets: true, icons: false, projects: vec![] }
    }
}
/// The page and the menus of the desktop change the same file. `now`: what is in it; `from`: what who changes it had seen; `to`:
/// what they made of it. Only what they changed goes to the file.
pub fn merge(now: &Config, from: &Config, to: &Config) -> Config {
    let all = merged(serde_json::to_value(now).unwrap_or_default(), from, to);
    serde_json::from_value(all).unwrap_or_else(|_| to.clone())
}
/// The same over what is written in the file, so that what this version does not know stays there: a name that a newer DarkHub
/// wrote, or one of another program.
pub fn merged(mut now: Value, from: &Config, to: &Config) -> Value {
    /// Lists of things that have an `id` change one by one.
    fn by_id(l: &[Value]) -> Option<Vec<&str>> {
        let ids: Vec<&str> = l.iter().map(|x| x.get("id").and_then(Value::as_str).filter(|i| !i.is_empty())).collect::<Option<_>>()?;
        (0..ids.len()).all(|n| !ids[..n].contains(&ids[n])).then_some(ids)
    }
    fn go(now: &mut Value, from: &Value, to: &Value) {
        if from == to {
            return;
        }
        if let (Value::Array(n), Value::Array(f), Value::Array(t)) = (&*now, from, to) && let (Some(ni), Some(fi), Some(ti)) = (by_id(n), by_id(f), by_id(t)) {
            let at = |ids: &[&str], l: &[Value], id: &str| ids.iter().position(|x| *x == id).map(|k| l[k].clone());
            let mut l: Vec<Value> = ti.iter().zip(t).filter_map(|(id, new)| match (at(&ni, n, id), at(&fi, f, id)) {
                (Some(mut here), Some(was)) => {
                    go(&mut here, &was, new);
                    Some(here)
                }
                // somebody took it away meanwhile, and here nothing was done to it
                (None, Some(was)) if was == *new => None,
                _ => Some(new.clone()),
            }).collect();
            // somebody else made it meanwhile
            l.extend(ni.iter().zip(n).filter(|(id, _)| !fi.contains(id) && !ti.contains(id)).map(|x| x.1.clone()));
            *now = Value::Array(l);
            return;
        }
        let (Value::Object(n), Value::Object(f), Value::Object(t)) = (&mut *now, from, to) else {
            *now = to.clone();
            return;
        };
        n.retain(|k, _| t.contains_key(k) || !f.contains_key(k));
        for (k, v) in t {
            // what the file does not say and nobody changed is written as it was read, and never as nothing
            if f.get(k) == Some(v) {
                n.entry(k.clone()).or_insert_with(|| v.clone());
                continue;
            }
            go(n.entry(k.clone()).or_insert(Value::Null), f.get(k).unwrap_or(&Value::Null), v);
        }
    }
    let v = |c: &Config| serde_json::to_value(c).unwrap_or_default();
    let to = v(to);
    if !now.is_object() {
        now = to.clone();
    }
    // what the file never said is as it was for who read it
    if let (Value::Object(n), Value::Object(t)) = (&mut now, &to) {
        for (k, v) in t {
            n.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    go(&mut now, &v(from), &to);
    now
}
/// The way the file is written. 1 had no number in it, and one widget of each at the sides; 2 has `custom.sections`.
pub const VERSION: u64 = 2;
const MARK: &str = "version";
/// The file as it was before the first time that this way was written, in `DIR`.
pub const OLD: &str = "desk-1.json";
/// The desktop as it was before the last time it was edited, in `DIR`.
pub const PREVIOUS: &str = "previous.json";
fn raw(f: &Path) -> Option<Value> {
    let b = std::fs::read(f).ok().filter(|b| b.len() < 4 << 20)?;
    serde_json::from_slice(b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b)).ok()
}
/// What is to be written in the file of the choices. `data`: the folder of DarkHub. A file of before is kept aside first: when
/// that cannot be done, nothing is written.
pub fn changed(data: &Path, from: &Config, to: &Config) -> std::io::Result<Value> {
    let f = data.join(CONFIG);
    let now = raw(&f).filter(Value::is_object);
    let version = now.as_ref().and_then(|v| v.get(MARK)).and_then(Value::as_u64).unwrap_or(1);
    let old = data.join(DIR).join(OLD);
    if now.is_some() && version < VERSION && !old.exists() {
        std::fs::create_dir_all(data.join(DIR))?;
        std::fs::copy(&f, &old)?;
    }
    let mut all = merged(now.unwrap_or_default(), from, to);
    all[MARK] = version.max(VERSION).into();
    Ok(all)
}
pub fn change(data: &Path, from: &Config, to: &Config) -> std::io::Result<()> {
    save(&data.join(CONFIG), &changed(data, from, to)?)
}
/// What an edit of the desktop may change, taken from `was`; everything else is as in `now`.
pub fn back(now: &Config, was: &Config) -> Config {
    Config { custom: was.custom.clone(), bars: was.bars, dock_hides: was.dock_hides, widgets: was.widgets, ..now.clone() }
}
/// Keeps `c` as the desktop to go back to.
pub fn remember(data: &Path, c: &Config) -> std::io::Result<()> {
    save(&data.join(DIR).join(PREVIOUS), c)
}
/// The desktop of before the last edit, or the one of before the file changed its way. None: there is nothing to go back to.
pub fn previous(data: &Path) -> Option<Config> {
    [PREVIOUS, OLD].iter().find_map(|f| load(&data.join(DIR).join(f)))
}

/// What is turned on while a game is open, and off again when it closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Play {
    /// Power, priority, graphics card and mouse, as the page of the game chose them.
    pub windows: bool,
    pub latency: bool,
    pub overlay: bool,
    pub clips: bool,
    /// The limit of frames; 0: none.
    pub fps: u32,
}
impl Default for Play {
    fn default() -> Self {
        Self { windows: true, latency: false, overlay: false, clips: false, fps: 0 }
    }
}
impl Play {
    /// None: DarkHub would not understand the name of this game.
    pub fn order(&self, game: &str) -> Option<String> {
        let ok = !game.is_empty() && game.len() <= 48 && game.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        let marks: String = [(self.windows, 'w'), (self.latency, 'l'), (self.overlay, 'o'), (self.clips, 'c')].iter().filter(|m| m.0).map(|m| m.1).collect();
        ok.then(|| format!("play.x{marks}{}-{game}", self.fps))
    }
    /// What an order asks for, and for which game.
    pub fn read(order: &str) -> Option<(Self, &str)> {
        let (how, game) = order.strip_prefix("play.x")?.split_once('-')?;
        let n = how.find(|c: char| c.is_ascii_digit())?;
        let (marks, fps) = (&how[..n], how[n..].parse().ok().filter(|f| *f <= 1000)?);
        let on = |c| marks.contains(c);
        (!game.is_empty()).then(|| (Self { windows: on('w'), latency: on('l'), overlay: on('o'), clips: on('c'), fps }, game))
    }
}
/// Only while the program that wrote it is open.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hub {
    pub pid: u32,
    pub on: Vec<String>,
}

/// What is on the desktop now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Show {
    #[default]
    Off,
    Live,
    /// A video: the baked drawing, or one of the person.
    Video,
    Still(Why),
}
/// Why it stands still.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Why {
    #[default]
    Asked,
    Game,
    Battery,
    Contrast,
    Remote,
    /// The person asked Windows for no animations.
    Calm,
    /// Windows has no driver for the graphics card.
    NoCard,
    /// The graphics card is so slow that even a few pictures a second would be felt.
    Slow,
    /// Nobody is looking: the screen is locked or off.
    Away,
    /// There is no known place behind the icons.
    NoPlace,
    /// The video is still being made.
    Baking,
    /// The scene did not open; the reason is in `State::error`.
    Failed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Check {
    /// Direct3D and the shader of the theme.
    Draw,
    /// A place behind the icons.
    Place,
    /// Our window is there, under the icons, with a picture in it.
    Behind,
    /// It left and the picture of Windows is back.
    Back,
    /// Videos are decoded.
    Video,
    /// Windows tells and takes the official picture.
    Picture,
    /// Windows says where its bar is, and ours can be drawn.
    Bars,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Report {
    /// The Windows it was made on. Another one: it is made again.
    pub build: u32,
    pub checks: Vec<(Check, bool, String)>,
}
impl Report {
    pub fn passed(&self, c: Check) -> bool {
        self.checks.iter().any(|x| x.0 == c && x.1)
    }
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct State {
    /// Of the guard and of the scene; 0 when it is not there.
    pub guard: u32,
    pub scene: u32,
    pub show: Show,
    /// 0..1 while a video is made.
    pub baking: Option<f32>,
    /// The scene that fell three times in a minute, and why: only the still picture in its place, with the rest as it is, until
    /// something is changed on the page or another version comes.
    pub scene_fell: Option<(String, String)>,
    /// The desktop had the daily pictures of Windows (Spotlight), which only the person can turn on again.
    pub spotlight: bool,
    pub error: String,
    pub report: Report,
    /// What the card was the last time. Looked at again a little after each start.
    pub power: Option<Power>,
    /// Of the bars and widgets.
    pub shell: u32,
    /// The bars fell three times in a minute: the one of Windows is back until something is changed on the page.
    pub shell_fell: bool,
    /// The still picture of the main monitor.
    pub picture: Option<PathBuf>,
}

/// `None`: missing, or not readable now. A value that is not understood (written by hand, or by a newer DarkHub) is as new, and
/// the others stay as they are.
pub fn load<T: serde::de::DeserializeOwned>(f: &Path) -> Option<T> {
    let b = std::fs::read(f).ok().filter(|b| b.len() < 4 << 20)?;
    let v: Value = serde_json::from_slice(b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b)).ok()?;
    T::deserialize(&v).ok().or_else(|| T::deserialize(&mend(v, &|v| T::deserialize(v).is_ok())?).ok())
}
/// What is left of `v` that `good` accepts.
fn mend(v: Value, good: &dyn Fn(&Value) -> bool) -> Option<Value> {
    if good(&v) {
        return Some(v);
    }
    let all = match v {
        Value::Object(all) => all,
        // one that is not understood does not take the others of its list
        Value::Array(l) => {
            let mut kept: Vec<Value> = vec![];
            for x in l {
                let x = mend(x, &|x| good(&Value::Array(kept.iter().chain([x]).cloned().collect())));
                kept.extend(x);
            }
            return Some(Value::Array(kept)).filter(good);
        }
        _ => return None,
    };
    let mut kept = serde_json::Map::new();
    for (name, x) in all {
        let x = mend(x, &|x| {
            let mut with = kept.clone();
            with.insert(name.clone(), x.clone());
            good(&Value::Object(with))
        });
        kept.extend(x.map(|x| (name, x)));
    }
    Some(Value::Object(kept)).filter(good)
}
/// In one step: who reads never finds half a file.
pub fn save<T: Serialize>(f: &Path, v: &T) -> std::io::Result<()> {
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d)?;
    }
    // a name of its own: two that write the same file at once would take it from each other
    static N: AtomicU32 = AtomicU32::new(0);
    let tmp = f.with_extension(format!("{}-{}.tmp", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let text = serde_json::to_vec_pretty(v)?;
    // on the disk before it takes the place of the old one: what is owed to the person survives a power cut
    let put = || {
        let mut o = std::fs::File::create(&tmp)?;
        o.write_all(&text)?;
        o.sync_all()
    };
    let done = put().and_then(|()| std::fs::rename(&tmp, f));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_game_is_asked_for_with_what_goes_on_with_it() {
        let p = Play { latency: true, clips: true, fps: 141, ..Default::default() };
        let o = p.order("g18f-ab").unwrap();
        assert_eq!((o.as_str(), Play::read(&o)), ("play.xwlc141-g18f-ab", Some((p, "g18f-ab"))));
        assert_eq!(Play::read("play.x0-g1"), Some((Play { windows: false, ..Default::default() }, "g1")));
        for bad in ["", "play.x-g1", "play.x0-", "play.xw9999-g1", "page.desk", "ana.tema"] {
            assert_eq!(Play::read(bad), None, "{bad}");
        }
        assert!(p.order("C:/x.exe").is_none() && p.order("").is_none());
    }
    #[test]
    fn two_may_write_at_once() {
        let d = std::env::temp_dir().join(format!("desk-model-two-{}", std::process::id()));
        let f = d.join("bar.json");
        std::thread::scope(|s| {
            for n in 0..4 {
                let f = &f;
                s.spawn(move || (0..60).for_each(|_| save(f, &n).unwrap()));
            }
        });
        assert!(load::<u32>(&f).is_some_and(|n| n < 4));
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn files_go_and_come_back() {
        let d = std::env::temp_dir().join(format!("desk-model-{}", std::process::id()));
        let f = d.join("a/state.json");
        assert_eq!(load::<State>(&f), None);
        let s = State { show: Show::Still(Why::Game), report: Report { build: 26300, checks: vec![(Check::Draw, true, "x".into())] }, ..Default::default() };
        save(&f, &s).unwrap();
        assert_eq!(load::<State>(&f), Some(s));
        std::fs::write(&f, "{").unwrap();
        assert_eq!(load::<State>(&f), None);
        // a file of an older version has fewer lines
        std::fs::write(&f, r#"{"on":true,"look":{"dark":true,"accent":true,"cursors":true,"borders":true}}"#).unwrap();
        assert_eq!(load::<Config>(&f), Some(Config { on: true, ..Default::default() }));
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn what_is_not_understood_does_not_take_the_rest() {
        let f = std::env::temp_dir().join(format!("desk-model-mend-{}.json", std::process::id()));
        std::fs::write(&f, r##"{"on":true,"tone":"#3b82f6","mode":"hologram","bars":"dock","look":{"dark":false,"accent":"yes","cursors":true,"sounds":true},"custom":{"ring":1.2,"clock":"moon","hide":["volume"]},"later":{"x":1},"projects":["C:/a"]}"##).unwrap();
        let (c, d) = (load::<Config>(&f).unwrap(), Config::default());
        assert_eq!((c.on, c.tone.as_str(), c.mode, c.bars, c.projects.len()), (true, "#3b82f6", d.mode, crate::shell::Layout::Dock, 1));
        assert_eq!((c.look, c.custom.ring, c.custom.clock, c.custom.hide.len()), (Look { dark: false, accent: false, cursors: true, sounds: true }, 1.2, d.custom.clock, 1));
        for bad in ["", "{", "1", "null", r#"{"on":tr"#] {
            std::fs::write(&f, bad).unwrap();
            assert_eq!(load::<Config>(&f), None, "{bad}");
        }
        std::fs::remove_file(f).unwrap();
    }
    #[test]
    fn two_that_change_the_file_keep_what_the_other_did() {
        let from = Config { on: true, ..Default::default() };
        let mut to = from.clone();
        to.custom.ring = 1.2;
        to.custom.widgets.insert("code".into(), [("gpu".to_string(), "left".to_string())].into());
        // the shortcut gave the bar of Windows back meanwhile
        let mut now = Config { bars: crate::shell::Layout::Windows, ..from.clone() };
        now.custom.bar_top = true;
        let both = merge(&now, &from, &to);
        assert_eq!((both.bars, both.custom.ring, both.custom.bar_top, both.custom.widgets.len()), (now.bars, 1.2, true, 1));
        // and lists change one by one
        let s = |id: &str, name: &str| crate::sections::Section { id: id.into(), name: name.into(), ..Default::default() };
        let with = |l: Vec<crate::sections::Section>| { let mut c = from.clone(); c.custom.sections = l; c };
        let names = |c: &Config| c.custom.sections.iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        let (a, b) = (with(vec![s("a", "a"), s("b", "b"), s("c", "c")]), with(vec![s("c", "c"), s("a", "A"), s("n", "new")]));
        let here = with(vec![s("a", "a"), s("b", "b"), s("c", "C"), s("m", "mine")]);
        assert_eq!(names(&merge(&here, &a, &b)), ["C", "A", "new", "mine"]);
        // what was taken away leaves
        assert!(merge(&both, &to, &from).custom.widgets.is_empty() && merge(&now, &from, &from) == now);
    }
    #[test]
    fn what_the_file_never_said_is_not_written_as_nothing() {
        fn nothing(v: &Value) -> bool {
            match v {
                Value::Null => true,
                Value::Object(o) => o.values().any(nothing),
                Value::Array(l) => l.iter().any(nothing),
                _ => false,
            }
        }
        let from = Config::default();
        let mut to = from.clone();
        to.custom.bar_size += 4.0;
        let all = merged(serde_json::json!({ "custom": { "hide": ["clock"], "new": 1 } }), &from, &to);
        // (an empty choice is written as `null` by itself)
        let own = serde_json::to_value(&to).unwrap();
        for (k, v) in all["custom"].as_object().unwrap() {
            assert!(!nothing(v) || own["custom"].get(k) == Some(v), "{k}");
        }
        assert!(all["custom"]["new"] == 1 && all["custom"]["hide"] == serde_json::json!(["clock"]));
        let c: Config = serde_json::from_value(all).unwrap();
        assert_eq!(c.custom.bar_size, to.custom.bar_size);
    }
    #[test]
    fn a_file_of_before_is_kept_and_nothing_of_it_is_lost() {
        let d = std::env::temp_dir().join(format!("desk-model-old-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        // as 1.2.7 wrote it, with something that it did not know
        let old = r#"{"on":true,"theme":"pokeralho.eclipse","tone":"ivory","later":{"x":1},"mode":"hologram","custom":{"ring":1.2,"soon":[1],"widgets":{"code":{"gpu":"left","player":"bottom"}},"games":{"count":8}},"bars":"single"}"#;
        std::fs::write(d.join(CONFIG), old).unwrap();
        let from = load::<Config>(&d.join(CONFIG)).unwrap();
        let t = crate::theme::Theme::read(include_str!("../../themes/pokeralho.eclipse/darkhub-theme.json")).unwrap();
        let mut to = from.clone();
        to.custom.own(&t)[0].widgets[0].scale = 1.5;
        change(&d, &from, &to).unwrap();
        let v: Value = serde_json::from_slice(&std::fs::read(d.join(CONFIG)).unwrap()).unwrap();
        assert_eq!((&v["later"]["x"], &v["custom"]["soon"][0], &v["mode"], &v["version"], &v["custom"]["ring"]), (&1.into(), &1.into(), &"hologram".into(), &2.into(), &Value::from(1.2f32)));
        assert_eq!(load::<Config>(&d.join(CONFIG)).unwrap(), to);
        assert_eq!(std::fs::read_to_string(d.join(DIR).join(OLD)).unwrap(), old);
        // the one of before the change is there to go back to, and only for what an edit changes
        let was = previous(&d).unwrap();
        let now = Config { tone: "#3b82f6".into(), ..to.clone() };
        assert_eq!((back(&now, &was).custom, back(&now, &was).tone), (from.custom.clone(), now.tone.clone()));
        // later the copy stays as it is, and a newer file keeps its number
        change(&d, &to, &from).unwrap();
        assert_eq!(std::fs::read_to_string(d.join(DIR).join(OLD)).unwrap(), old);
        std::fs::write(d.join(CONFIG), r#"{"version":7,"on":true}"#).unwrap();
        change(&d, &from, &to).unwrap();
        assert_eq!(raw(&d.join(CONFIG)).unwrap()["version"], 7);
        remember(&d, &to).unwrap();
        assert_eq!(previous(&d), Some(to));
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn one_widget_that_is_not_understood_does_not_take_the_others() {
        let f = std::env::temp_dir().join(format!("desk-model-list-{}.json", std::process::id()));
        std::fs::write(&f, r#"{"custom":{"sections":[{"id":"a","widgets":[{"id":"x","use":"gpu","place":{"anchor":"moon","x":4}},{"id":"y","use":"ports"},7],"when":[{"kind":"weather"},{"kind":"hours","from":1,"to":2}]},"b"]}}"#).unwrap();
        let c = load::<Config>(&f).unwrap();
        let a = &c.custom.sections[0];
        assert_eq!((c.custom.sections.len(), a.widgets.len(), a.when.len(), a.widgets[0].place.as_ref().map(|p| p.x)), (1, 2, 1, Some(4)));
        std::fs::remove_file(f).unwrap();
    }
}
