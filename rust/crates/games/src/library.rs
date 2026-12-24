//! Games the user keeps: file, limits and the read-only import from the Electron edition.
use crate::fsx::{self, Res, fail};
use dh_core::settings;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Game {
    pub id: String,
    pub name: String,
    pub exe_path: String,
    pub args: String,
    pub working_dir: String,
    pub cover_path: String,
    pub steam_app_id: String,
    pub tags: Vec<String>,
    pub profiles: Vec<Profile>,
    pub default_profile_id: String,
    pub optiscaler: Opti,
    pub playtime_seconds: u64,
    pub play_count: u64,
    pub last_played_at: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// What to change while the game runs. Every one of them is undone when it closes.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub power_plan_high: bool,
    pub process_priority_high: bool,
    pub disable_fullscreen_optimizations: bool,
    pub gpu_high_performance: bool,
    pub disable_mouse_acceleration: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Opti {
    pub enabled: bool,
    pub apply_on_launch: bool,
    pub target_dir: String,
    pub loader: String,
    pub upscaler: String,
    pub input_api: String,
    pub frame_gen: String,
    pub include_agility_sdk: bool,
}
impl Default for Opti {
    fn default() -> Self {
        let a = || "auto".to_string();
        Self { enabled: false, apply_on_launch: false, target_dir: String::new(), loader: a(), upscaler: a(), input_api: a(), frame_gen: "off".into(), include_agility_sdk: false }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Library {
    pub games: Vec<Game>,
    /// The Electron library was already offered: it is copied only once.
    pub imported: bool,
}

pub fn new_id() -> String {
    let mut b = [0u8; 8];
    let _ = getrandom::fill(&mut b); // the clock below keeps ids apart even without randomness
    format!("g{:x}{:x}", fsx::now_ms(), u64::from_le_bytes(b))
}

fn cut(s: &str, n: usize) -> String {
    s.trim().chars().filter(|c| !c.is_control()).take(n).collect()
}

impl Game {
    pub fn from_exe(name: &str, exe: &Path) -> Self {
        Game { name: name.into(), exe_path: exe.display().to_string(), working_dir: exe.parent().map(|p| p.display().to_string()).unwrap_or_default(), ..Default::default() }
    }
    pub fn dir(&self) -> PathBuf {
        if self.working_dir.is_empty() { Path::new(&self.exe_path).parent().map(PathBuf::from).unwrap_or_default() } else { PathBuf::from(&self.working_dir) }
    }
    pub fn profile(&self) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == self.default_profile_id)
    }
    /// Limits and required fields, applied to everything that is typed or imported.
    pub fn tidy(mut self) -> Res<Self> {
        self.name = cut(&self.name, 120);
        self.exe_path = cut(&self.exe_path.replace('/', "\\"), 1000);
        self.args = cut(&self.args, 2000);
        self.working_dir = cut(&self.working_dir, 1000);
        self.steam_app_id = self.steam_app_id.trim().chars().take_while(char::is_ascii_digit).take(12).collect();
        if self.name.is_empty() {
            return Err(fail("Nome é obrigatório.", "Name is required."));
        }
        let p = Path::new(&self.exe_path);
        if !p.is_absolute() || !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
            return Err(fail("Escolha um executável .exe.", "Choose an .exe program."));
        }
        let mut tags: Vec<String> = vec![];
        for t in self.tags.iter().map(|t| cut(t, 40).to_lowercase()) {
            if !t.is_empty() && !tags.contains(&t) && tags.len() < 30 {
                tags.push(t);
            }
        }
        self.tags = tags;
        for p in &mut self.profiles {
            p.name = cut(&p.name, 80);
            if p.id.is_empty() {
                p.id = new_id();
            }
        }
        if self.id.is_empty() {
            self.id = new_id();
            self.created_at = fsx::now_ms();
        }
        self.updated_at = fsx::now_ms();
        Ok(self)
    }
}

impl Library {
    /// Fails when a file is there and cannot be read: taken for empty, the next save would replace it.
    pub fn load(file: &Path) -> std::io::Result<Self> {
        let read = |f: &Path| settings::read(f).map(|b| b.map(|b| serde_json::from_slice::<Library>(&b)));
        let now = read(file)?;
        if let Some(Ok(l)) = now {
            return Ok(l);
        }
        let before = read(&bak(file))?.and_then(Result::ok).unwrap_or_default();
        if now.is_some() {
            // damaged: kept aside, and the copy of the previous save takes its place
            let _ = std::fs::rename(file, file.with_extension("broken"));
        }
        Ok(before)
    }
    pub fn save(&self, file: &Path) -> Res<()> {
        if file.is_file() {
            std::fs::copy(file, bak(file))?;
        }
        Ok(settings::write_atomic(file, &serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?)?)
    }
    pub fn get(&self, id: &str) -> Option<&Game> {
        self.games.iter().find(|g| g.id == id)
    }
    pub fn upsert(&mut self, g: Game) -> Res<String> {
        let g = g.tidy()?;
        let id = g.id.clone();
        match self.games.iter_mut().find(|x| x.id == id) {
            // the form may be older than what a running game added
            Some(x) => {
                // the cover found for the old name or id is not of this game any more
                let stale = (&x.name, &x.steam_app_id) != (&g.name, &g.steam_app_id) && x.cover_path == g.cover_path && crate::covers::found(&g.cover_path);
                let cover_path = if stale { String::new() } else { g.cover_path.clone() };
                *x = Game { playtime_seconds: x.playtime_seconds, play_count: x.play_count, last_played_at: x.last_played_at, cover_path, ..g }
            }
            None => self.games.push(g),
        }
        Ok(id)
    }
    /// Adds the games whose program is not in the list yet; says how many.
    pub fn add_new(&mut self, list: Vec<Game>) -> usize {
        let before = self.games.len();
        for g in list {
            if let Ok(g) = g.tidy() {
                if !self.games.iter().any(|x| fsx::key(&x.exe_path) == fsx::key(&g.exe_path)) {
                    self.games.push(g);
                }
            }
        }
        self.games.len() - before
    }
}

fn bak(f: &Path) -> PathBuf {
    f.with_added_extension("bak")
}

/// Games of the Electron edition's file, whatever extra or odd fields it has.
pub fn from_electron(v: &Value) -> Vec<Game> {
    let s = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    let n = |v: &Value| v.as_f64().filter(|x| *x > 0.0).unwrap_or(0.0);
    let list = v["games"].as_array().map_or(&[][..], Vec::as_slice);
    list.iter().map(|g| {
        let o = &g["optiscaler"];
        let or = |v: &Value, d: &str| { let x = s(v); if x.is_empty() { d.to_string() } else { x } };
        Game {
            id: s(&g["id"]),
            name: s(&g["name"]),
            exe_path: s(&g["exePath"]),
            args: s(&g["args"]),
            working_dir: s(&g["workingDir"]),
            cover_path: s(&g["coverPath"]).trim_start_matches("local-resource://").to_string(),
            steam_app_id: s(&g["steamAppId"]),
            tags: g["tags"].as_array().map(|a| a.iter().map(s).collect()).unwrap_or_default(),
            profiles: g["profiles"].as_array().map(|a| a.iter().map(|p| {
                let on = |k: &str| p["tweaks"][k] == true;
                Profile { id: s(&p["id"]), name: s(&p["name"]), power_plan_high: on("powerPlanHigh"), process_priority_high: on("processPriorityHigh"), disable_fullscreen_optimizations: on("disableFullscreenOptimizations"), gpu_high_performance: on("gpuHighPerformance"), disable_mouse_acceleration: on("disableMouseAcceleration") }
            }).collect()).unwrap_or_default(),
            default_profile_id: s(&g["defaultProfileId"]),
            optiscaler: Opti { enabled: o["enabled"] == true, apply_on_launch: o["applyOnLaunch"] == true, target_dir: s(&o["targetDir"]), loader: or(&o["loader"], "auto"), upscaler: or(&o["upscaler"], "auto"), input_api: or(&o["inputApi"], "auto"), frame_gen: or(&o["frameGen"], "off"), include_agility_sdk: o["includeAgilitySdk"] == true },
            playtime_seconds: n(&g["playtimeSeconds"]) as u64,
            play_count: n(&g["playCount"]) as u64,
            last_played_at: n(&g["lastPlayedAt"]) as i64,
            created_at: n(&g["createdAt"]) as i64,
            updated_at: 0,
        }
    }).collect()
}

fn file() -> PathBuf {
    settings::data_dir().join("library.json")
}

/// None until it could be read.
static LIB: Mutex<Option<Library>> = Mutex::new(None);

fn read() -> Res<Library> {
    let mut l = Library::load(&file()).map_err(|e| fail("A biblioteca não pôde ser lida (outro programa pode estar usando o arquivo). Nada foi alterado.", "The library could not be read (another program may be using the file). Nothing was changed.").with(e))?;
    if !l.imported {
        let old = settings::electron_dir().join("library.games.json");
        if let Some(v) = std::fs::read(old).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
            l.add_new(from_electron(&v));
            l.imported = true;
            let _ = l.save(&file()); // not saved: imported again next time, nothing is lost
        }
    }
    Ok(l)
}

/// The library as it is now. Loads from disk the first time: call from a thread, not from `show`.
pub fn get() -> Res<Library> {
    let mut l = LIB.lock().unwrap_or_else(|e| e.into_inner());
    if l.is_none() {
        *l = Some(read()?);
    }
    Ok(l.clone().unwrap_or_default())
}
pub fn all() -> Library {
    get().unwrap_or_default()
}

/// Changes and saves the library. When the file cannot be written the change is dropped, so the screen never shows
/// something that is not on disk.
pub fn change<T>(f: impl FnOnce(&mut Library) -> Res<T>) -> Res<T> {
    let mut l = LIB.lock().unwrap_or_else(|e| e.into_inner());
    let mut next = match &*l {
        Some(l) => l.clone(),
        None => read()?,
    };
    let r = f(&mut next)?;
    next.save(&file())?;
    *l = Some(next);
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsx::temp;
    fn game(n: &str) -> Game {
        Game::from_exe(n, Path::new(&format!(r"C:\Games\{n}\{n}.exe")))
    }
    #[test]
    fn limits_and_required_fields() {
        assert!(Game::default().tidy().is_err());
        assert!(Game { exe_path: "game.exe".into(), name: "x".into(), ..Default::default() }.tidy().is_err());
        assert!(Game { exe_path: r"C:\a.bat".into(), name: "x".into(), ..Default::default() }.tidy().is_err());
        let g = Game { tags: vec![" RPG ".into(), "rpg".into(), "".into()], steam_app_id: "620&x=1".into(), name: "a".repeat(300), ..game("G") }.tidy().unwrap();
        assert_eq!((g.tags.len(), g.steam_app_id.as_str(), g.name.len()), (1, "620", 120));
        assert!(!g.id.is_empty() && g.created_at > 0);
    }
    #[test]
    fn save_recover_and_import() {
        let d = temp("lib");
        let f = d.join("library.json");
        let mut l = Library::default();
        assert_eq!(l.add_new(vec![game("A"), game("a"), game("B")]), 2);
        l.save(&f).unwrap();
        let id = l.games[0].id.clone();
        l.upsert(Game { name: "A2".into(), ..l.get(&id).unwrap().clone() }).unwrap();
        assert_eq!(l.games.len(), 2);
        l.save(&f).unwrap();
        assert_eq!(Library::load(&f).unwrap(), l);
        // a damaged file comes back from the previous save
        std::fs::write(&f, b"{oops").unwrap();
        assert_eq!(Library::load(&f).unwrap().get(&id).unwrap().name, "A");
        assert!(f.with_extension("broken").exists());
        // in use by another program: an error, not an empty library nor the older copy
        use std::os::windows::fs::OpenOptionsExt;
        l.save(&f).unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&f).unwrap();
        assert!(Library::load(&f).is_err());
        drop(held);
        // the cover found on its own goes with the old name; one chosen by the user stays
        let auto = settings::data_dir().join("covers").join("x.img").display().to_string();
        for (cover, left) in [(auto.as_str(), ""), (r"C:\my.png", r"C:\my.png")] {
            l.games[0].cover_path = cover.into();
            let same = l.games[0].clone();
            l.upsert(same.clone()).unwrap();
            assert_eq!(l.games[0].cover_path, cover);
            l.upsert(Game { name: format!("{}!", same.name), ..same }).unwrap();
            assert_eq!(l.games[0].cover_path, left);
        }
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn electron_file_is_understood() {
        let v = serde_json::json!({"games":[{"id":"x","name":"Hades","exePath":"C:/G/Hades.exe","steamAppId":1145360,"coverPath":"local-resource://C:\\c.jpg","playtimeSeconds":61.7,"playCount":2,"lastPlayedAt":null,"defaultProfileId":"p","profiles":[{"id":"p","name":"Max","tweaks":{"powerPlanHigh":true,"disableNagle":true}}],"optiscaler":{"enabled":true,"loader":"winmm.dll"}},{"name":"broken"}]});
        let mut l = Library::default();
        assert_eq!(l.add_new(from_electron(&v)), 1);
        let g = &l.games[0];
        assert_eq!((g.exe_path.as_str(), g.steam_app_id.as_str(), g.cover_path.as_str(), g.playtime_seconds), (r"C:\G\Hades.exe", "1145360", r"C:\c.jpg", 61));
        assert!(g.profile().unwrap().power_plan_high && g.optiscaler.loader == "winmm.dll" && g.optiscaler.upscaler == "auto");
    }
}
