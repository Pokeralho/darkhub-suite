//! Games the user keeps: file, limits, what the stores bring to it and the read-only import from the Electron edition.
use crate::discover::Found;
use crate::fsx::{self, Res, fail};
use dh_core::settings;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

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
    /// One of `discover::STORES`, or empty: added by hand.
    pub store: String,
    /// What the store calls it.
    pub store_id: String,
    /// Where the store put it: all of its programs are below.
    pub install_dir: String,
    /// The store opens it, as the shortcut of the store does. Otherwise its program is opened.
    pub by_store: bool,
    pub hidden: bool,
    /// Found by itself and not looked at yet.
    pub is_new: bool,
    pub shop: Shop,
}

/// What the store and the disk say of a game. Read again each time, never typed.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Shop {
    pub size: u64,
    /// Played, as the store counts it, and with another account of this PC.
    pub seconds: u64,
    pub last: i64,
    pub other: bool,
    pub icon: String,
    /// Its program is not on this PC any more, or its disk is not connected.
    pub gone: bool,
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

impl Profile {
    pub fn any(&self) -> bool {
        self.power_plan_high || self.process_priority_high || self.disable_fullscreen_optimizations || self.gpu_high_performance || self.disable_mouse_acceleration
    }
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
    /// The stores were read once: what appears from now on is new.
    pub scanned: bool,
    /// Start of the last session added.
    pub counted: i64,
    /// When each game was open, the oldest first: what DarkHub followed itself, never what the stores say.
    pub sessions: Vec<Session>,
}
/// Years of playing every day, and still a small file.
const SESSIONS: usize = 3000;

/// The time of the open game, in a file of its own until the game closes.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Session {
    pub game: String,
    /// Milliseconds since 1970. No two sessions have the same.
    pub start: i64,
    pub seconds: u64,
    /// Start and seconds of each stretch, when the PC slept in the middle. Only until it is counted.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<(i64, u64)>,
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
    /// Folder with all of its programs.
    pub fn root(&self) -> PathBuf {
        if self.install_dir.is_empty() { self.dir() } else { PathBuf::from(&self.install_dir) }
    }
    pub fn profile(&self) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == self.default_profile_id)
    }
    /// Another program of the same game. The folder it starts in goes along, unless the person chose one.
    pub fn change_exe(&mut self, exe: &Path) {
        if self.working_dir.is_empty() || Path::new(&self.exe_path).parent() == Some(Path::new(&self.working_dir)) {
            self.working_dir = exe.parent().map(|p| p.display().to_string()).unwrap_or_default();
        }
        self.exe_path = exe.display().to_string();
    }
    /// The last time, whoever counted it.
    pub fn last(&self) -> i64 {
        self.last_played_at.max(self.shop.last)
    }
    /// The longest count, to put the most played first. The two are never added: the store also counts what is opened here.
    pub fn played(&self) -> u64 {
        self.playtime_seconds.max(self.shop.seconds)
    }
    /// The options of Windows for this game, all at once. Off keeps which ones were chosen.
    pub fn prepare(&mut self, on: bool, name: &str) {
        if !on {
            self.default_profile_id.clear();
            return;
        }
        if self.profile().is_none() {
            if self.profiles.is_empty() {
                self.profiles.push(Profile { id: new_id(), name: name.into(), ..Default::default() });
            }
            self.default_profile_id = self.profiles[0].id.clone();
        }
        let id = self.default_profile_id.clone();
        if let Some(p) = self.profiles.iter_mut().find(|p| p.id == id && !p.any()) {
            // exclusive full screen is only for who asks: neither the overlay nor the clips get along with it
            *p = Profile { id, name: std::mem::take(&mut p.name), power_plan_high: true, process_priority_high: true, disable_fullscreen_optimizations: false, gpu_high_performance: true, disable_mouse_acceleration: true };
        }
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
                *x = Game { playtime_seconds: x.playtime_seconds, play_count: x.play_count, last_played_at: x.last_played_at, shop: x.shop.clone(), hidden: x.hidden, cover_path, ..g }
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
    /// Brings what the stores have on this PC and answers with the names that are new here. A game that was here keeps
    /// what the person chose and how it opens; a new one enters when its program is known. `gone`: programs that are not
    /// on the disk, by `fsx::key`.
    pub fn merge(&mut self, list: &[Found], gone: &HashSet<String>) -> Vec<String> {
        let there = |g: &Game| !gone.contains(&fsx::key(&g.exe_path));
        let mut added = vec![];
        for f in list {
            let of = |ok: &dyn Fn(&Game) -> bool| self.games.iter().position(ok);
            let below = |g: &Game| fsx::inside(Path::new(&g.exe_path), &f.dir);
            let i = of(&|g| g.store == f.store && !f.id.is_empty() && g.store_id == f.id)
                .or_else(|| of(&|g| g.store.is_empty() && (below(g) || f.exe.as_ref().is_some_and(|e| fsx::key(e) == fsx::key(&g.exe_path)))))
                .or_else(|| of(&|g| g.store.is_empty() && !f.app_id.is_empty() && g.steam_app_id == f.app_id));
            let i = match (i, &f.exe) {
                (Some(i), _) => i,
                // the store where it was bought did not tell of it this time (an update, a disk that is away): still one game
                (None, Some(exe)) if matches!(f.store, "Ubisoft" | "EA" | "Battle.net") && self.games.iter().any(|g| there(g) && (below(g) || fsx::key(&g.exe_path) == fsx::key(exe))) => continue,
                (None, Some(exe)) => {
                    let by_store = crate::discover::opens(f.store, &f.id);
                    let Ok(g) = (Game { store: f.store.into(), store_id: f.id.clone(), by_store, is_new: self.scanned, ..Game::from_exe(&f.name, exe) }).tidy() else { continue };
                    added.push(g.name.clone());
                    self.games.push(g);
                    self.games.len() - 1
                }
                (None, None) => continue,
            };
            let g = &mut self.games[i];
            if !there(g) && let Some(e) = f.exe.as_ref().filter(|e| fsx::key(e) != fsx::key(&g.exe_path)) {
                g.change_exe(e); // an update changed the name of the program
            } else if there(g) && !fsx::inside(Path::new(&g.exe_path), &f.dir) {
                continue; // another copy of the same game, which the person added: it stays as it is
            }
            if g.steam_app_id.is_empty() {
                g.steam_app_id = f.app_id.clone();
            }
            (g.store, g.store_id, g.install_dir) = (f.store.into(), f.id.clone(), f.dir.display().to_string());
            g.shop = Shop { size: f.size, seconds: f.seconds, last: f.last, other: f.other, icon: f.icon.as_ref().map(|i| i.display().to_string()).unwrap_or_default(), gone: false };
        }
        for g in &mut self.games {
            // the store may still have a game whose program has another name now
            let listed = list.iter().any(|f| g.store == f.store && g.store_id == f.id && g.by_store);
            g.shop.gone = gone.contains(&fsx::key(&g.exe_path)) && !listed;
        }
        added
    }
    /// Adds the time of a session. Once, however many times it is asked: a crash may leave the file of one that is in.
    pub fn count(&mut self, s: &Session) {
        if s.start == self.counted {
            return;
        }
        self.counted = s.start;
        if let Some(g) = self.games.iter_mut().find(|g| g.id == s.game) {
            g.play_count += 1;
            g.playtime_seconds += s.seconds;
            g.last_played_at = g.last_played_at.max(s.start);
            g.is_new = false;
            self.sessions.extend(crate::playtime::stretches(s));
            let old = self.sessions.len().saturating_sub(SESSIONS);
            self.sessions.drain(..old);
        }
    }
    /// Takes a game out. One of a store would come back by itself, so it is only hidden; one added by hand is erased.
    pub fn remove(&mut self, id: &str) {
        match self.games.iter().position(|g| g.id == id) {
            Some(i) if self.games[i].store.is_empty() => {
                self.games.remove(i);
                self.sessions.retain(|s| s.game != id);
            }
            Some(i) => self.games[i].hidden = true,
            None => {}
        }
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
            ..Default::default()
        }
    }).collect()
}

/// Tests have a library of their own, never the one of who runs them.
fn file() -> PathBuf {
    let f = settings::data_dir().join("library.json");
    #[cfg(test)]
    {
        // the folder is of this test program, and what the last run left there is not of this one
        static NEW: std::sync::Once = std::sync::Once::new();
        NEW.call_once(|| ["json", "json.bak"].iter().for_each(|x| _ = std::fs::remove_file(f.with_extension(x))));
    }
    f
}

/// None until it could be read. Held only to look at the pointer or to change it: the window never waits for the disk.
static LIB: Mutex<Option<Arc<Library>>> = Mutex::new(None);
fn lib() -> MutexGuard<'static, Option<Arc<Library>>> {
    LIB.lock().unwrap_or_else(|e| e.into_inner())
}
/// Who reads the file or changes the library: one at a time.
static WRITE: Mutex<()> = Mutex::new(());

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

/// What was read or saved last; never touches the disk. None until somebody asked with `get`.
pub fn shared() -> Option<Arc<Library>> {
    lib().clone()
}
fn loaded() -> Res<Arc<Library>> {
    if let Some(l) = shared() {
        return Ok(l);
    }
    let l = Arc::new(read()?);
    *lib() = Some(l.clone());
    Ok(l)
}
/// The library as it is now. Loads from disk the first time: call from a thread, not from `show`.
pub fn get() -> Res<Arc<Library>> {
    if let Some(l) = shared() {
        return Ok(l);
    }
    let _one = WRITE.lock().unwrap_or_else(|e| e.into_inner());
    loaded()
}
pub fn all() -> Library {
    get().map(|l| (*l).clone()).unwrap_or_default()
}

/// Changes and saves the library; the only way to write it. When the file cannot be written the change is dropped, so the
/// screen never shows something that is not on disk. Call from a thread.
pub fn change<T>(f: impl FnOnce(&mut Library) -> Res<T>) -> Res<T> {
    let _one = WRITE.lock().unwrap_or_else(|e| e.into_inner());
    let was = loaded()?;
    let mut next = (*was).clone();
    let r = f(&mut next)?;
    if next != *was {
        next.save(&file())?;
        *lib() = Some(Arc::new(next));
    }
    Ok(r)
}

/// Reads the stores and brings the library up to date, in pieces, so that games show as they are found. Takes seconds the
/// first time: run in a thread. `news` runs after each piece; `all` as in `discover::look`.
pub fn refresh(all: bool, mut news: impl FnMut(Res<()>)) {
    let bring = |list: &[Found], end: bool| {
        // the disk is asked before the library is held
        let gone = get()?.games.iter().filter(|g| !Path::new(&g.exe_path).is_file()).map(|g| fsx::key(&g.exe_path)).collect();
        change(|l| {
            l.merge(list, &gone);
            l.scanned |= end;
            Ok(())
        })
    };
    let list = crate::discover::look(all, |l| news(bring(l, false)));
    news(bring(&list, true));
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
    fn found(store: &'static str, id: &str, name: &str) -> Found {
        let dir = PathBuf::from(format!(r"D:\Lib\{name}"));
        Found { name: name.into(), store, id: id.into(), app_id: if store == "Steam" { id.into() } else { String::new() }, exe: Some(dir.join(r"bin\g.exe")), dir, size: 5, ..Default::default() }
    }
    fn none() -> HashSet<String> {
        HashSet::new()
    }
    #[test]
    fn games_of_the_stores_enter_once() {
        let mut l = Library::default();
        let list = [found("Steam", "620", "Portal 2"), found("Riot", "valorant.live", "VALORANT"), found("GOG", "9", "Witcher"), Found { exe: None, ..found("Steam", "4906770", "Playtest") }];
        assert_eq!(l.merge(&list, &none()), ["Portal 2", "VALORANT", "Witcher"]);
        assert_eq!(l.games.iter().map(|g| (g.by_store, g.is_new, g.steam_app_id.as_str())).collect::<Vec<_>>(), [(true, false, "620"), (true, false, ""), (false, false, "")]);
        assert_eq!((l.games[0].install_dir.as_str(), l.games[0].working_dir.as_str(), l.games[0].shop.size), (r"D:\Lib\Portal 2", r"D:\Lib\Portal 2\bin", 5));
        l.scanned = true;
        let once = l.clone();
        assert!(l.merge(&list, &none()).is_empty() && l == once);
        // what the person did stays, and only what comes later is new
        (l.games[0].name, l.games[0].by_store) = ("P2".into(), false);
        l.remove(&l.games[1].id.clone());
        assert_eq!(l.merge(&[&list[..], &[found("Epic", "a:b:c", "Hades")]].concat(), &none()), ["Hades"]);
        assert_eq!((l.games.len(), l.games[0].name.as_str(), l.games[0].by_store, l.games[1].hidden, l.games[3].is_new), (4, "P2", false, true, true));
    }
    #[test]
    fn games_of_ubisoft_ea_and_battlenet_enter() {
        let mut l = Library::default();
        let list = [found("Ubisoft", "1803", "Far Cry"), found("EA", "Origin.OFR.50.1", "Fire"), found("Battle.net", "fenris", "Diablo"), found("Battle.net", "wow_classic", "Classic")];
        assert_eq!(l.merge(&list, &none()).len(), 4);
        // only the store that has a way to open the very game
        assert_eq!(l.games.iter().map(|g| (g.store.as_str(), g.by_store, g.steam_app_id.as_str())).collect::<Vec<_>>(), [("Ubisoft", true, ""), ("EA", false, ""), ("Battle.net", true, ""), ("Battle.net", false, "")]);
        l.games[0].by_store = false;
        assert!(l.merge(&list, &none()).is_empty() && l.games.len() == 4 && !l.games[0].by_store);
    }
    #[test]
    fn a_game_of_steam_that_steam_does_not_tell_of_does_not_come_again_from_its_maker() {
        let mut l = Library::default();
        l.merge(&[found("Steam", "552520", "Far Cry")], &none());
        assert!(l.merge(&[found("Ubisoft", "1803", "Far Cry")], &none()).is_empty() && l.games.len() == 1 && l.games[0].store == "Steam");
        // taken out of Steam and installed by the maker, with another program: a game again
        let gone = HashSet::from([fsx::key(&l.games[0].exe_path)]);
        let other = Found { exe: Some(PathBuf::from(r"D:\Lib\Far Cry\bin\new.exe")), ..found("Ubisoft", "1803", "Far Cry") };
        assert_eq!(l.merge(&[other], &gone).len(), 1);
    }
    #[test]
    fn a_game_that_was_here_is_the_same_game() {
        let mut l = Library::default();
        let by_hand = |n: &str, exe: &str, id: &str| Game { steam_app_id: id.into(), ..Game::from_exe(n, Path::new(exe)) };
        // the launcher inside the folder of the store; the same number, in another folder; another game
        l.add_new(vec![by_hand("Mine", r"D:\Lib\Portal 2\portal.exe", ""), by_hand("Copy", r"E:\old\hades.exe", "1145360"), by_hand("Other", r"E:\x.exe", "")]);
        let was = l.clone();
        let list = [found("Steam", "620", "Portal 2"), found("Steam", "1145360", "Hades")];
        assert!(l.merge(&list, &none()).is_empty());
        let g = &l.games[0];
        assert_eq!((g.name.as_str(), g.store.as_str(), g.steam_app_id.as_str(), g.by_store, g.exe_path.as_str()), ("Mine", "Steam", "620", false, was.games[0].exe_path.as_str()));
        assert_eq!(l.games[1..], was.games[1..]);
        // the old copy is erased: the entry follows to the one that exists
        l.merge(&list, &[fsx::key(r"E:\old\hades.exe"), fsx::key(r"E:\x.exe")].into());
        assert_eq!((l.games[1].exe_path.as_str(), l.games[1].working_dir.as_str(), l.games[1].shop.gone), (r"D:\Lib\Hades\bin\g.exe", r"D:\Lib\Hades\bin", false));
        assert!(l.games[2].shop.gone);
        // uninstalled: it stays, with its hours, and says so
        l.merge(&[], &[fsx::key(&l.games[1].exe_path)].into());
        assert!(l.games.len() == 3 && l.games[1].shop.gone && !l.games[0].shop.gone);
    }
    #[test]
    fn removing() {
        let mut l = Library::default();
        l.add_new(vec![game("A")]);
        l.merge(&[found("GOG", "1", "B")], &none());
        for id in l.games.iter().map(|g| g.id.clone()).collect::<Vec<_>>() {
            l.remove(&id);
        }
        assert!(l.games.len() == 1 && l.games[0].hidden && l.merge(&[found("GOG", "1", "B")], &none()).is_empty() && l.games[0].hidden);
        // what was typed on its page a moment before does not bring it back
        l.upsert(Game { hidden: false, tags: vec!["co-op".into()], ..l.games[0].clone() }).unwrap();
        assert!(l.games[0].hidden && l.games[0].tags == ["co-op"]);
    }
    #[test]
    fn a_session_counts_once() {
        let mut l = Library::default();
        l.add_new(vec![game("A")]);
        let s = Session { game: l.games[0].id.clone(), start: 5000, seconds: 90, ..Default::default() };
        l.count(&s);
        l.count(&s); // DarkHub closed between saving the library and erasing the file
        assert_eq!((l.games[0].playtime_seconds, l.games[0].play_count, l.games[0].last_played_at), (90, 1, 5000));
        l.count(&Session { start: 9000, ..s });
        l.count(&Session { game: "erased".into(), start: 9500, seconds: 1, ..Default::default() });
        assert_eq!((l.games[0].playtime_seconds, l.games[0].play_count, l.games[0].last_played_at), (180, 2, 9000));
        // the PC slept in the middle: one session, on the two days it was played. One that lasted nothing leaves no mark
        l.count(&Session { game: l.games[0].id.clone(), start: 20_000, seconds: 70, parts: vec![(20_000, 60), (90_000_000, 10), (95_000_000, 0)] });
        assert_eq!(l.sessions.iter().map(|s| (s.start, s.seconds, s.parts.len())).collect::<Vec<_>>(), [(5000, 90, 0), (9000, 90, 0), (20_000, 60, 0), (90_000_000, 10, 0)]);
        assert_eq!((l.games[0].playtime_seconds, l.games[0].play_count), (250, 3));
        // the file does not grow for ever: the oldest go
        (0..SESSIONS as i64).for_each(|n| l.count(&Session { game: l.games[0].id.clone(), start: 100_000_000 + n, seconds: 1, ..Default::default() }));
        assert_eq!((l.sessions.len(), l.sessions[0].start), (SESSIONS, 100_000_000));
        // erased with the game, as the question says
        l.remove(&l.games[0].id.clone());
        assert!(l.games.is_empty() && l.sessions.is_empty());
    }
    #[test]
    fn one_switch_for_the_options_of_windows() {
        let mut g = game("A");
        g.prepare(true, "Padrão");
        assert!(g.profile().is_some_and(|p| p.power_plan_high && p.disable_mouse_acceleration && !p.disable_fullscreen_optimizations && p.name == "Padrão"));
        let id = g.default_profile_id.clone();
        g.profiles[0].disable_mouse_acceleration = false;
        g.prepare(false, "");
        assert!(g.profile().is_none());
        g.prepare(true, "");
        assert!(g.default_profile_id == id && !g.profiles[0].disable_mouse_acceleration && g.profiles.len() == 1);
    }
    #[test]
    fn a_file_of_before_the_stores_still_reads() {
        let old = r#"{"games":[{"id":"g1","name":"Hades","exePath":"C:\\G\\Hades.exe","args":"-w","workingDir":"C:\\G","coverPath":"","steamAppId":"1145360","tags":[],"profiles":[],"defaultProfileId":"","optiscaler":{"enabled":false},"playtimeSeconds":61,"playCount":2,"lastPlayedAt":7,"createdAt":1,"updatedAt":1}],"imported":true}"#;
        let l: Library = serde_json::from_str(old).unwrap();
        let g = &l.games[0];
        assert!(!l.scanned && !g.by_store && !g.hidden && g.store.is_empty() && g.last() == 7 && g.played() == 61 && g.root() == Path::new(r"C:\G"));
        // the name other programs read
        assert!(serde_json::to_string(&l).unwrap().contains(r#""exePath":"C:\\G\\Hades.exe""#));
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
