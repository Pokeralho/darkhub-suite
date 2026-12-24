//! Cover pictures from the public Steam store, kept on disk. Only the game's name or Steam id is sent.
use dh_core::{settings, web};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::Duration;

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

fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Pictures to try, best first, from the store's asset list.
pub fn candidates(app: &str, assets: &Value) -> Vec<String> {
    let base = "https://shared.akamai.steamstatic.com/store_item_assets/";
    let fmt = assets["asset_url_format"].as_str().unwrap_or("");
    let named = |k: &str| assets[k].as_str().filter(|f| !fmt.is_empty() && !f.contains("..") && !f.contains("//")).map(|f| format!("{base}{}", fmt.replace("${FILENAME}", f)));
    let mut v: Vec<String> = ["library_capsule_2x", "library_capsule"].into_iter().filter_map(named).collect();
    v.push(format!("{base}steam/apps/{app}/library_600x900_2x.jpg"));
    v.extend(named("header"));
    v.push(format!("{base}steam/apps/{app}/header.jpg"));
    v
}

fn bytes(url: &str) -> Option<Vec<u8>> {
    let mut r = web::agent(Duration::from_secs(20)).get(url).call().ok()?;
    let b = r.body_mut().with_config().limit(15 << 20).read_to_vec().ok()?;
    image::load_from_memory(&b).ok()?; // only what really is a picture is kept
    Some(b)
}

fn folder() -> PathBuf {
    settings::data_dir().join("covers")
}
/// This picture was found here, not chosen by the user.
pub fn found(cover: &str) -> bool {
    Path::new(cover).parent() == Some(&folder())
}
fn cache(name: &str, app: &str) -> PathBuf {
    let k = if app.is_empty() { clean_name(name).to_lowercase() } else { format!("app{app}") };
    let h: String = Sha256::digest(k).iter().take(16).map(|b| format!("{b:02x}")).collect();
    folder().join(h + ".img")
}

/// Cover of a game: from disk, or downloaded once. None when the store has no such game or there is no connection.
pub fn find(name: &str, app: &str) -> Option<PathBuf> {
    let file = cache(name, app);
    if file.is_file() {
        return Some(file);
    }
    let app = if app.is_empty() {
        let q = clean_name(name);
        if q.len() < 2 {
            return None;
        }
        let v = web::get_json(&format!("https://store.steampowered.com/api/storesearch/?term={}&l=english&cc=US", enc(&q))).ok()?;
        v["items"][0]["id"].to_string().trim_matches('"').chars().filter(char::is_ascii_digit).collect::<String>()
    } else {
        app.to_string()
    };
    if app.is_empty() {
        return None;
    }
    let ask = format!(r#"{{"ids":[{{"appid":{app}}}],"context":{{"language":"english","country_code":"US"}},"data_request":{{"include_assets":true}}}}"#);
    let v = web::get_json(&format!("https://api.steampowered.com/IStoreBrowseService/GetItems/v1/?input_json={}", enc(&ask))).unwrap_or_default();
    let b = candidates(&app, &v["response"]["store_items"][0]["assets"]).iter().find_map(|u| bytes(u))?;
    settings::write_atomic(&file, &b).ok()?;
    Some(file)
}

/// Picture decoded and reduced to card size.
pub fn decode(file: &Path) -> Option<([usize; 2], Vec<u8>)> {
    let i = image::ImageReader::open(file).ok()?.with_guessed_format().ok()?.decode().ok()?.thumbnail(300, 450).to_rgba8();
    Some(([i.width() as usize, i.height() as usize], i.into_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_and_addresses() {
        assert_eq!(clean_name("HollowKnight_Silksong [v1.2] HQ"), "Hollow Knight Silksong");
        assert_eq!(clean_name("DOOM™ Eternal"), "DOOM Eternal");
        assert_eq!(enc("a&b ç"), "a%26b%20%C3%A7");
        let c = candidates("620", &serde_json::json!({"asset_url_format":"steam/apps/620/${FILENAME}?t=1","library_capsule":"x/lib.jpg","header":"../h.jpg"}));
        assert_eq!(c[0], "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/620/x/lib.jpg?t=1");
        assert_eq!(c.len(), 3);
    }
}
