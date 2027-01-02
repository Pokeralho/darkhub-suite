//! `darkhub-theme.json`. A theme comes from strangers: everything is checked here before anything is opened or drawn.
use crate::colour::Colour;
use serde::Deserialize;
use std::collections::BTreeMap;

pub const FILE: &str = "darkhub-theme.json";
/// What a theme may ask for. The engine gives nothing that is not in this list.
pub const PERMISSIONS: [&str; 8] = ["media.read", "media.control", "audio.spectrum", "sensors", "darkhub.read", "darkhub.actions", "git.read", "ports.read"];
/// The colours that the engine itself needs.
const NEEDED: [&str; 3] = ["ground", "corona", "iris"];

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Theme {
    pub schema_version: u32,
    #[serde(rename = "type")]
    pub kind: String,
    /// `author.name`, also the name of its folder.
    pub id: String,
    pub version: String,
    /// By language: `pt-BR`, `en-US`.
    pub name: BTreeMap<String, String>,
    #[serde(default)]
    pub description: BTreeMap<String, String>,
    pub author: Author,
    #[serde(default)]
    pub license: String,
    pub windows: Windows,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub network: Vec<String>,
    pub tokens: Tokens,
    /// The same theme in other colours, chosen on the page.
    #[serde(default)]
    pub tones: Vec<Tone>,
    #[serde(default)]
    pub windows_look: Look,
    pub wallpaper: Wallpaper,
    /// Bars and a dock in place of the bar of Windows.
    #[serde(default)]
    pub surfaces: Vec<crate::shell::Surface>,
    #[serde(default)]
    pub profiles: Vec<crate::shell::Profile>,
}
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Author {
    pub github: String,
}
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Windows {
    pub min: u32,
}
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Tokens {
    pub color: BTreeMap<String, String>,
}
/// The colours that change; the others stay as they are.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Tone {
    pub id: String,
    pub name: BTreeMap<String, String>,
    pub color: BTreeMap<String, String>,
}
/// What the theme suggests for Windows itself. Each one is only applied when the person turns it on.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Look {
    pub mode: String,
    /// The name of a colour of the theme.
    pub accent: String,
    /// Folders of the theme with `arrow.cur`... and `notice.wav`...
    pub cursors: String,
    pub sounds: String,
}
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Wallpaper {
    pub shader: String,
    #[serde(default)]
    pub live: Live,
    #[serde(default)]
    pub baked: Baked,
    #[serde(default)]
    pub still: Still,
    pub place: Place,
    #[serde(default)]
    pub wake: Vec<String>,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct Live {
    /// While there is sound; `rest` in silence, 0 for the same.
    pub fps: u32,
    pub rest: u32,
    /// Seconds after which everything that moves is where it was.
    pub period: f32,
    /// How far from its centre something moves, in parts of the smaller side: the rest of the screen is drawn once. 0: everywhere.
    pub reach: f32,
    /// How strong it answers to the sound.
    pub lines: f32,
}
impl Default for Live {
    fn default() -> Self {
        Self { fps: 30, rest: 0, period: 24.0, reach: 0.0, lines: 1.0 }
    }
}
#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct Baked {
    pub fps: u32,
}
impl Default for Baked {
    fn default() -> Self {
        Self { fps: 30 }
    }
}
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Still {
    #[serde(default)]
    pub when: Vec<String>,
}
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Place {
    pub landscape: [f32; 2],
    pub portrait: [f32; 2],
    pub radius: f32,
}

/// What is wrong, by its place in the file: the editor and the page show it as it is.
pub type Wrong = Vec<String>;

impl Theme {
    pub fn read(text: &str) -> Result<Self, Wrong> {
        let mut t: Self = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| vec![e.to_string()])?;
        t.profiles.iter_mut().for_each(|p| crate::sections::name(&mut p.widgets));
        let wrong = t.check();
        if wrong.is_empty() { Ok(t) } else { Err(wrong) }
    }
    fn check(&self) -> Wrong {
        let mut w = vec![];
        let mut ask = |ok: bool, what: String| {
            if !ok {
                w.push(what);
            }
        };
        ask(self.schema_version == 1, format!("schemaVersion: {} is not 1", self.schema_version));
        ask(self.kind == "theme", format!("type: {:?} is not \"theme\"", self.kind));
        ask(good_id(&self.id), format!("id: {:?} is not author.name in small letters", self.id));
        ask(self.version.split('.').count() == 3 && self.version.split('.').all(|n| n.parse::<u16>().is_ok()), format!("version: {:?} is not 1.2.3", self.version));
        ask(["pt-BR", "en-US"].iter().any(|l| self.name.get(*l).is_some_and(|n| !n.trim().is_empty() && n.chars().count() <= 40)), "name: needs pt-BR or en-US, up to 40 letters".into());
        ask(self.windows.min >= crate::OLDEST, format!("windows.min: {} is older than {}", self.windows.min, crate::OLDEST));
        for p in &self.permissions {
            ask(PERMISSIONS.contains(&p.as_str()), format!("permissions: {p:?} does not exist"));
        }
        for n in &self.network {
            let host = n.strip_prefix("https://").unwrap_or("");
            ask(host.contains('.') && host.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.".contains(&b)), format!("network: {n:?} is not https://host"));
        }
        for (k, v) in &self.tokens.color {
            ask(Colour::parse(v).is_some(), format!("tokens.color.{k}: {v:?} is not a colour"));
        }
        for k in NEEDED {
            ask(self.tokens.color.contains_key(k), format!("tokens.color.{k}: missing"));
        }
        ask(self.tones.len() <= 6, "tones: more than 6".into());
        for t in &self.tones {
            ask((1..=32).contains(&t.id.len()) && t.id.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'), format!("tones: {:?} is not a name in small letters", t.id));
            for (k, v) in &t.color {
                ask(self.tokens.color.contains_key(k) && Colour::parse(v).is_some(), format!("tones.{}.{k}: {v:?} is not a colour of the theme", t.id));
            }
        }
        let look = &self.windows_look;
        ask(look.mode.is_empty() || ["dark", "light"].contains(&look.mode.as_str()), format!("windowsLook.mode: {:?} is not dark or light", look.mode));
        ask(look.accent.is_empty() || self.tokens.color.contains_key(&look.accent), format!("windowsLook.accent: {:?} is not a colour of the theme", look.accent));
        for (k, v) in [("cursors", &look.cursors), ("sounds", &look.sounds)] {
            ask(v.is_empty() || inside(v), format!("windowsLook.{k}: {v:?} is not a folder of the theme"));
        }
        let p = &self.wallpaper;
        ask(inside(&p.shader) && p.shader.ends_with(".wgsl"), format!("wallpaper.shader: {:?} is not a .wgsl of the theme", p.shader));
        ask((1..=60).contains(&p.live.fps), format!("wallpaper.live.fps: {} is not from 1 to 60", p.live.fps));
        ask(p.live.rest <= p.live.fps, format!("wallpaper.live.rest: {} is more than fps", p.live.rest));
        ask((0.0..=2.0).contains(&p.live.reach), format!("wallpaper.live.reach: {} is not from 0 to 2", p.live.reach));
        ask((0.0..=2.0).contains(&p.live.lines), format!("wallpaper.live.lines: {} is not from 0 to 2", p.live.lines));
        ask((2.0..=60.0).contains(&p.live.period), format!("wallpaper.live.period: {} is not from 2 to 60", p.live.period));
        ask([24, 30, 60].contains(&p.baked.fps), format!("wallpaper.baked.fps: {} is not 24, 30 or 60", p.baked.fps));
        for s in &p.still.when {
            ask(["battery", "highContrast", "remoteSession"].contains(&s.as_str()), format!("wallpaper.still.when: {s:?} does not exist"));
        }
        for x in p.place.landscape.iter().chain(&p.place.portrait).chain([&p.place.radius]) {
            ask((0.0..=1.0).contains(x), format!("wallpaper.place: {x} is not from 0 to 1"));
        }
        crate::shell::check(&self.surfaces, &self.profiles, &self.tokens.color, &mut ask);
        w
    }
    /// In this language, or in the one there is.
    pub fn said<'a>(words: &'a BTreeMap<String, String>, lang: &str) -> &'a str {
        words.get(lang).or_else(|| words.values().next()).map_or("", String::as_str)
    }
    pub fn colour(&self, name: &str) -> Option<Colour> {
        Colour::parse(self.tokens.color.get(name)?)
    }
    /// Takes the colours of one of its tones, or a colour of the person (`#rrggbb`) for what has light. One that it does not have
    /// changes nothing.
    pub fn tone(&mut self, id: &str) {
        if id.starts_with('#') && Colour::parse(id).is_some() {
            self.tokens.color.insert("iris".into(), id.into());
        }
        if let Some(t) = self.tones.iter().find(|t| t.id == id) {
            self.tokens.color.extend(t.color.clone());
        }
    }
    pub fn still_when(&self, what: &str) -> bool {
        self.wallpaper.still.when.iter().any(|w| w == what)
    }
}

pub fn good_id(id: &str) -> bool {
    let part = |p: &str| (1..=32).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    id.split_once('.').is_some_and(|(a, n)| part(a) && part(n))
}
/// A path that cannot leave the folder of the theme: plain names, one after the other.
pub fn inside(path: &str) -> bool {
    !path.is_empty() && path.len() <= 120 && path.split('/').all(|p| !p.is_empty() && !p.starts_with('.') && !p.ends_with('.') && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ECLIPSE: &str = include_str!("../../themes/pokeralho.eclipse/darkhub-theme.json");

    #[test]
    fn eclipse_is_a_good_theme() {
        let t = Theme::read(ECLIPSE).unwrap();
        assert_eq!((t.id.as_str(), Theme::said(&t.name, "pt-BR"), t.wallpaper.live.fps), ("pokeralho.eclipse", "Eclipse", 60));
        let mut white = t.clone();
        white.tone("ivory");
        white.tone("nothing");
        assert!(white.colour("iris") != t.colour("iris") && white.colour("corona") == t.colour("corona"));
        assert!(t.still_when("battery") && t.colour("corona").is_some());
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../themes").join(&t.id);
        for f in [&t.wallpaper.shader, &t.windows_look.cursors, &t.windows_look.sounds] {
            assert!(dir.join(f).exists(), "{f}");
        }
    }
    #[test]
    fn what_a_stranger_could_try_is_refused() {
        let mut v: serde_json::Value = serde_json::from_str(ECLIPSE).unwrap();
        let mut wrong = |path: &str, new: serde_json::Value| {
            let at = v.pointer_mut(path).unwrap();
            let old = std::mem::replace(at, new);
            let e = Theme::read(&v.to_string()).err().unwrap_or_default();
            *v.pointer_mut(path).unwrap() = old;
            e.join("; ")
        };
        for (path, new) in [
            ("/wallpaper/shader", "../../secret.wgsl"), ("/wallpaper/shader", "C:/x.wgsl"), ("/wallpaper/shader", r"\\\\server\\x.wgsl"), ("/wallpaper/shader", "a.dll"),
            ("/windowsLook/cursors", ".."), ("/windowsLook/accent", "nothing"), ("/id", "Pokeralho.Eclipse"), ("/id", "a"), ("/network/0", "http://a.b"), ("/network/0", "https://a.b/c?x"),
            ("/permissions/0", "files.write"), ("/tokens/color/iris", "javascript"), ("/tones/0/color/iris", "red"), ("/tones/0/id", "A b"), ("/version", "1.0"), ("/type", "mod"),
            ("/surfaces/0/fill", "panel/9"), ("/surfaces/0/start/0/use", "shell"), ("/surfaces/1/edge", "top"), ("/profiles/0/widgets/0/use", "x"),
        ] {
            assert!(!wrong(path, new.into()).is_empty(), "{path} {new}");
        }
        assert!(!wrong("/wallpaper/live/fps", 1000.into()).is_empty());
        assert!(!wrong("/wallpaper/live/period", 0.into()).is_empty());
        assert!(!wrong("/windows/min", 10240.into()).is_empty());
        assert!(Theme::read("{").is_err() && Theme::read("").is_err() && Theme::read("[]").is_err());
    }
}
