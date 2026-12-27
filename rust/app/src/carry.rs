//! The preferences in one file, for another PC or for after formatting. Only what is a choice of the person: nothing of this PC
//! (undo records, paths of games, history) and nothing secret (vault, servers and accounts have their own copies).
use dh_core::settings;
use serde_json::{Map, Value};
use std::path::Path;

const NAMES: [&str; 14] = ["settings", "overlay", "pacer", "converter", "ocr", "devtools-colors", "ps-snippets", "security-rules", "library-view", "sensor-alerts", "maintenance", "clips", "diskmap", "tips"];
/// What belongs to the PC and not to the person, in `settings`.
const HERE: [&str; 5] = ["window", "maximized", "welcomed", "crash_seen", "opened"];
/// Waits for the next start: the pages keep their preferences in memory and would write them back over the new ones.
const WAITING: &str = "carry-in.json";

/// The file to save, and how many tools are in it.
pub fn pack(dir: &Path) -> std::io::Result<(Vec<u8>, usize)> {
    let mut files = Map::new();
    for name in NAMES {
        if let Some(b) = settings::read(&dir.join(format!("{name}.json")))? && let Ok(mut v) = serde_json::from_slice::<Value>(settings::no_bom(&b)) {
            if let (true, Some(o)) = (name == "settings", v.as_object_mut()) {
                HERE.iter().for_each(|k| _ = o.remove(*k));
            }
            files.insert(name.into(), v);
        }
    }
    let n = files.len();
    Ok((serde_json::to_vec_pretty(&serde_json::json!({ "darkhub": 1, "version": env!("CARGO_PKG_VERSION"), "files": files }))?, n))
}

/// Checks the file and leaves it for the next start. None: it is not one of ours, or there is nothing in it.
pub fn receive(dir: &Path, bytes: &[u8]) -> std::io::Result<Option<usize>> {
    let v: Value = serde_json::from_slice(settings::no_bom(bytes)).unwrap_or_default();
    let n = known(&v).count();
    if v["darkhub"] != 1 || n == 0 {
        return Ok(None);
    }
    settings::write_atomic(&dir.join(WAITING), bytes)?;
    Ok(Some(n))
}
fn known(v: &Value) -> impl Iterator<Item = (&'static str, &Value)> {
    NAMES.into_iter().filter_map(|n| Some((n, v["files"].get(n)?))).filter(|(_, x)| x.is_object() || x.is_array())
}

/// At the start, before anything reads a preference. What each file had is kept beside it as `.before`.
pub fn apply(dir: &Path) {
    let file = dir.join(WAITING);
    let Ok(Some(b)) = settings::read(&file) else { return };
    let _ = std::fs::remove_file(&file); // first: one that breaks the start must not do it for ever
    let v: Value = serde_json::from_slice(settings::no_bom(&b)).unwrap_or_default();
    for (name, new) in known(&v) {
        let f = dir.join(format!("{name}.json"));
        let mut new = new.clone();
        let old = settings::read(&f).ok().flatten();
        if let (true, Some(o)) = (name == "settings", new.as_object_mut()) {
            let old: Value = old.as_deref().and_then(|b| serde_json::from_slice(settings::no_bom(b)).ok()).unwrap_or_default();
            for k in HERE {
                o.remove(k);
                if let Some(x) = old.get(k) {
                    o.insert(k.into(), x.clone());
                }
            }
        }
        if old.is_some() && std::fs::copy(&f, f.with_extension("before")).is_err() {
            continue; // without a copy of what was there it stays as it is
        }
        if let Ok(b) = serde_json::to_vec_pretty(&new) {
            let _ = settings::write_atomic(&f, &b);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preferences_go_to_another_pc_and_the_rest_stays() {
        let root = std::env::temp_dir().join(format!("dh-carry-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        for d in [&a, &b] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(a.join("settings.json"), r#"{"language":"en-US","pins":["ocr"],"window":[1,2,3,4],"welcomed":true}"#).unwrap();
        std::fs::write(a.join("pacer.json"), r#"{"fps":120}"#).unwrap();
        std::fs::write(a.join("vault.json"), r#"{"secret":1}"#).unwrap();
        std::fs::write(b.join("settings.json"), r#"{"language":"pt-BR","window":[9,9,9,9]}"#).unwrap();
        let (file, n) = pack(&a).unwrap();
        assert_eq!(n, 2);
        assert!(!String::from_utf8_lossy(&file).contains("secret"));
        assert_eq!(receive(&b, b"{}").unwrap(), None);
        assert_eq!(receive(&b, br#"{"darkhub":1,"files":{"vault":{"x":1}}}"#).unwrap(), None);
        assert_eq!(receive(&b, &file).unwrap(), Some(2));
        apply(&b);
        let read = |f: &str| serde_json::from_slice::<Value>(&std::fs::read(b.join(f)).unwrap()).unwrap();
        let s = read("settings.json");
        assert_eq!((&s["language"], &s["window"][0], &s["pins"][0], s.get("welcomed")), (&"en-US".into(), &9.into(), &"ocr".into(), None));
        assert_eq!(read("pacer.json")["fps"], 120);
        assert_eq!(read("settings.before")["language"], "pt-BR");
        assert!(!b.join(WAITING).exists() && !b.join("vault.json").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
