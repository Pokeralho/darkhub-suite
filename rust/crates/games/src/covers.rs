//! Where the pictures of a game come from: chosen by the person, Steam's own files on this PC, what was saved before, and
//! then the public Steam store. Only the game's name or its number on Steam is sent.
use crate::art::{self, Kind};
use crate::library::Game;
use crate::{fsx, steam};
use dh_core::{settings, web};
use eframe::egui::{Rect, Ui};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Paints the cover of a game over the whole rectangle (what does not fit is cut, never squeezed); without one, a card in
/// the game's own colour. It loads by itself.
pub fn paint(ui: &Ui, r: Rect, g: &Game, radius: f32) {
    art::cover(ui, r, g, radius, 1.0);
}

/// Folder and file names turned into something a store search finds.
pub fn clean_name(s: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    let mut last = ' ';
    for c in s.chars() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' => depth = (depth - 1).max(0),
            _ if depth > 0 => {}
            '_' | '-' | '.' | '™' | '®' | '©' => out.push(' '),
            _ => {
                if c.is_uppercase() && last.is_lowercase() {
                    out.push(' ');
                }
                out.push(c);
            }
        }
        last = c;
    }
    out.split_whitespace().filter(|w| !w.eq_ignore_ascii_case("hq")).collect::<Vec<_>>().join(" ")
}
/// The same game as two stores write it: signs, spaces and the kind of edition do not count. Anything else is another
/// game, and the picture of another game is worse than none.
fn same_name(a: &str, b: &str) -> bool {
    let plain = |s: &str| {
        let s = clean_name(s).to_lowercase().replace("game of the year", "");
        let words = s.split(|c: char| !c.is_alphanumeric()).filter(|w| !["edition", "deluxe", "definitive", "complete", "ultimate", "standard", "gold", "goty", "windows", "pc"].contains(w));
        words.collect::<String>()
    };
    let a = plain(a);
    !a.is_empty() && a == plain(b)
}

pub fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn folder() -> PathBuf {
    settings::data_dir().join("covers")
}
/// This picture was found by DarkHub, in this edition or in the one before, not chosen by the person.
pub fn found(cover: &str) -> bool {
    let p = Path::new(cover);
    p.parent() == Some(&folder()) || fsx::inside(p, &settings::electron_dir().join("covers"))
}
fn hash(k: &str) -> String {
    Sha256::digest(k).iter().take(16).map(|b| format!("{b:02x}")).collect()
}
/// Where the picture of the store is kept.
fn saved(g: &Game, kind: Kind) -> PathBuf {
    let k = if g.steam_app_id.is_empty() { clean_name(&g.name).to_lowercase() } else { format!("app{}", g.steam_app_id) };
    folder().join(hash(&k) + match kind { Kind::Hero => ".hero", Kind::Logo => ".logo", _ => ".img" })
}

/// The picture, when it is already on this PC.
pub fn local(g: &Game, kind: Kind) -> Option<PathBuf> {
    let file = |p: PathBuf| p.is_file().then_some(p);
    let own = || Some(&g.cover_path).filter(|c| kind == Kind::Cover && !c.is_empty()).and_then(|c| file(c.into()));
    let names: &[&str] = match kind {
        Kind::Cover => &["library_capsule.jpg", "library_600x900.jpg"],
        Kind::Hero => &["library_hero.jpg"],
        Kind::Logo => &["logo.png"],
        Kind::Icon => return [&g.shop.icon, &g.exe_path].into_iter().filter(|p| !p.is_empty()).find_map(|p| file(p.into())),
    };
    own().filter(|_| !found(&g.cover_path)).or_else(|| steam::picture(&steam::root()?, &g.steam_app_id, names)).or_else(|| file(saved(g, kind))).or_else(own)
}
/// Riot's games are in no other store: the search would only find something with a similar name.
pub fn may_be_online(g: &Game, kind: Kind) -> bool {
    kind != Kind::Icon && g.store != "Riot" && !cfg!(test) && !fresh(&saved(g, kind).with_added_extension("none"))
}
/// The store said no less than a day ago.
fn fresh(none: &Path) -> bool {
    std::fs::metadata(none).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e < Duration::from_secs(24 * 3600)))
}

const CDN: &str = "https://shared.akamai.steamstatic.com/store_item_assets/";
/// Pictures to try, best first, from the store's asset list.
pub fn candidates(kind: Kind, app: &str, assets: &Value) -> Vec<String> {
    let fmt = assets["asset_url_format"].as_str().unwrap_or("");
    let named = |k: &&str| assets[*k].as_str().filter(|f| !fmt.is_empty() && !f.contains("..") && !f.contains("//")).map(|f| format!("{CDN}{}", fmt.replace("${FILENAME}", f)));
    let plain = |f: &&str| format!("{CDN}steam/apps/{app}/{f}");
    let (new, old, last): (&[&str], &[&str], &[&str]) = match kind {
        Kind::Hero => (&["library_hero"], &["library_hero.jpg"], &[]),
        Kind::Logo => (&[], &["logo.png"], &[]),
        _ => (&["library_capsule_2x", "library_capsule"], &["library_600x900_2x.jpg", "library_600x900.jpg"], &["header"]),
    };
    let mut v: Vec<String> = new.iter().filter_map(named).chain(old.iter().map(plain)).chain(last.iter().filter_map(named)).collect();
    if !last.is_empty() {
        v.push(plain(&"header.jpg"));
    }
    v
}

/// Nobody answered: it says nothing about the picture.
struct Offline;
/// None when the store has no picture there.
fn bytes(url: &str) -> Result<Option<Vec<u8>>, Offline> {
    let mut r = match web::shared().get(url).call() {
        Ok(r) => r,
        // how `ureq` writes an answer like 404
        Err(e) if e.to_string().starts_with("http status") => return Ok(None),
        Err(_) => return Err(Offline),
    };
    let b = r.body_mut().with_config().limit(15 << 20).read_to_vec().map_err(|_| Offline)?;
    Ok(image::load_from_memory(&b).is_ok().then_some(b)) // only what really is a picture is kept
}
/// Number of the game on Steam, searched by its name when it is not known.
fn number(g: &Game) -> Result<Option<String>, Offline> {
    if !g.steam_app_id.is_empty() {
        return Ok(Some(g.steam_app_id.clone()));
    }
    let q = clean_name(&g.name);
    if q.len() < 2 {
        return Ok(None);
    }
    let file = folder().join(hash(&q.to_lowercase()) + ".app");
    if let Some(n) = std::fs::read_to_string(&file).ok().filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
        return Ok(Some(n));
    }
    let v = web::get_json(&format!("https://store.steampowered.com/api/storesearch/?term={}&l=english&cc=US", enc(&q))).map_err(|_| Offline)?;
    let n = pick(&v, &g.name);
    if let Some(n) = &n {
        let _ = settings::write_atomic(&file, n.as_bytes());
    }
    Ok(n)
}
fn pick(search: &Value, name: &str) -> Option<String> {
    let one = search["items"].as_array()?.iter().find(|i| i["name"].as_str().is_some_and(|n| same_name(n, name)))?;
    Some(one["id"].as_u64()?.to_string())
}

/// The picture from the store, saved for the next time. What the store does not have is not asked again for a day.
pub fn fetch(g: &Game, kind: Kind) -> Option<PathBuf> {
    let file = saved(g, kind);
    let look = || -> Result<Option<Vec<u8>>, Offline> {
        let Some(app) = number(g)? else { return Ok(None) };
        let assets = if kind == Kind::Logo { Value::Null } else {
            let ask = format!(r#"{{"ids":[{{"appid":{app}}}],"context":{{"language":"english","country_code":"US"}},"data_request":{{"include_assets":true}}}}"#);
            web::get_json(&format!("https://api.steampowered.com/IStoreBrowseService/GetItems/v1/?input_json={}", enc(&ask))).unwrap_or_default()
        };
        for u in candidates(kind, &app, &assets["response"]["store_items"][0]["assets"]) {
            if let Some(b) = bytes(&u)? {
                return Ok(Some(b));
            }
        }
        Ok(None)
    };
    match look() {
        Ok(Some(b)) => {
            settings::write_atomic(&file, &b).ok()?;
            Some(file)
        }
        Ok(None) => {
            let _ = settings::write_atomic(&file.with_added_extension("none"), b"");
            None
        }
        Err(Offline) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_and_addresses() {
        assert_eq!(clean_name("HollowKnight_Silksong [v1.2] HQ"), "Hollow Knight Silksong");
        assert_eq!(clean_name("DOOM™ Eternal"), "DOOM Eternal");
        assert_eq!(enc("a&b ç"), "a%26b%20%C3%A7");
        let assets = serde_json::json!({"asset_url_format":"steam/apps/620/${FILENAME}?t=1","library_capsule":"x/lib.jpg","library_hero":"y/hero.jpg","header":"../h.jpg"});
        let c = candidates(Kind::Cover, "620", &assets);
        assert_eq!(c[0], "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/620/x/lib.jpg?t=1");
        assert_eq!(c.len(), 4);
        assert_eq!(candidates(Kind::Hero, "620", &assets)[0], "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/620/y/hero.jpg?t=1");
        assert_eq!(candidates(Kind::Logo, "620", &Value::Null), ["https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/620/logo.png"]);
    }
    #[test]
    fn only_the_same_game_gives_its_picture() {
        for (a, b) in [("HollowKnight Silksong", "Hollow Knight: Silksong"), ("The Witcher 3 Wild Hunt GOTY", "The Witcher® 3: Wild Hunt - Game of the Year Edition"), ("cyberpunk 2077", "Cyberpunk 2077")] {
            assert!(same_name(a, b), "{a} / {b}");
        }
        for (a, b) in [("Portal", "Portal 2"), ("VALORANT", "Valorant Chronicles"), ("", ""), ("BioShock", "BioShock Remastered")] {
            assert!(!same_name(a, b), "{a} / {b}");
        }
        let v = serde_json::json!({"total":2,"items":[{"type":"app","name":"Portal 2","id":620},{"type":"app","name":"Portal","id":400}]});
        assert_eq!((pick(&v, "portal").as_deref(), pick(&v, "Half-Life"), pick(&Value::Null, "Portal")), (Some("400"), None, None));
    }
    #[test]
    fn a_picture_of_the_edition_before_is_not_a_choice() {
        let old = settings::electron_dir().join(r"covers\a.jpg").display().to_string();
        let mine = settings::data_dir().join(r"covers\b.img").display().to_string();
        assert!(found(&old) && found(&mine) && !found(r"D:\pictures\c.png") && !found(""));
    }
}
