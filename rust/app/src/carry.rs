//! The preferences in one file, for another PC or for after formatting. Only what is a choice of the person: nothing of this PC
//! (undo records, paths, history), nothing secret (vault, servers and accounts have their own copies) and nothing that
//! lets a file through the protection: this one may come from somebody else.
use dh_core::settings;
use serde_json::{Map, Value};
use std::path::Path;

const NAMES: [&str; 17] = ["desk", "share", "files", "autoclicker", "settings", "overlay", "pacer", "converter", "ocr", "youtube", "devtools-colors", "ps-snippets", "library-view", "sensor-alerts", "maintenance", "clips", "diskmap"];
/// What belongs to the PC and not to the person: it neither goes nor comes. `a.b` is inside `a`.
fn here(name: &str) -> &'static [&'static str] {
    match name {
        "settings" => &["window", "maximized", "welcomed", "crash_seen", "opened", "pending", "invited"],
        // the engine is told by the page, not by the file
        "desk" => &["on", "startup", "video", "own", "projects"],
        // and nothing of who made the file may start to be sent
        "share" => &["config.folder", "config.monitor", "config.regionMonitor", "config.autoUpload", "links", "imported"],
        "files" => &["own", "pins", "recent", "window", "maximized"],
        "autoclicker" => &["on"],
        "overlay" => &["power", "settings.logFolder", "settings.monitor"],
        "pacer" => &["game"],
        "youtube" => &["dir", "cookies_browser", "cookies_file"],
        // recording the screen all the time and opening the microphone take a click on this PC
        "clips" => &["folder", "monitor", "replay", "watch", "mic"],
        "maintenance" => &["history"],
        "diskmap" => &["folders"],
        _ => &[],
    }
}
/// When each task last ran: with the date of another PC, or of a plan that was off, one would run as soon as DarkHub opens.
/// And whether it installs by itself, which was accepted on the other PC, with the terms of each program.
const DATES: [&str; 5] = ["enabledAt", "lastRunAt", "lastAttemptAt", "failures", "options"];
/// Takes out what is not of the person, and puts back what `old`, the file of this PC, had there.
fn own(name: &str, new: &mut Value, old: &Value) {
    for path in here(name) {
        let (inside, key) = path.split_once('.').map_or((None, *path), |(a, b)| (Some(a), b));
        let (at, was) = match inside {
            Some(a) => (new.get_mut(a), &old[a]),
            None => (Some(&mut *new), old),
        };
        if let Some(o) = at.and_then(Value::as_object_mut) {
            o.remove(key);
            if let Some(x) = was.get(key) {
                o.insert(key.into(), x.clone());
            }
        }
    }
    if name == "maintenance" && let Some(tasks) = new.get_mut("tasks").and_then(Value::as_object_mut) {
        for t in tasks.values_mut().filter_map(Value::as_object_mut) {
            DATES.iter().for_each(|k| _ = t.remove(*k));
        }
    }
}
/// Waits for the next start: the pages keep their preferences in memory and would write them back over the new ones.
const WAITING: &str = "carry-in.json";

/// The file to save, and how many tools are in it.
pub fn pack(dir: &Path) -> std::io::Result<(Vec<u8>, usize)> {
    let mut files = Map::new();
    for name in NAMES {
        if let Some(b) = settings::read(&dir.join(format!("{name}.json")))? && let Ok(mut v) = serde_json::from_slice::<Value>(settings::no_bom(&b)) {
            own(name, &mut v, &Value::Null);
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
        let Ok(old) = settings::read(&f) else { continue }; // held by another program: not the same as not being there
        own(name, &mut new, &old.as_deref().and_then(|b| serde_json::from_slice(settings::no_bom(b)).ok()).unwrap_or_default());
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
    fn what_is_of_the_pc_neither_goes_nor_comes() {
        let v = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        let mut o = v(r#"{"settings":{"monitor":"X","logFolder":"D:\\log","scale":2}}"#);
        own("overlay", &mut o, &v(r#"{"settings":{"monitor":"Y","scale":1}}"#));
        assert_eq!(o, v(r#"{"settings":{"monitor":"Y","scale":2}}"#));
        // what the installer left, and the answer about the desktop
        let mut s = v(r#"{"pins":["ocr"],"pending":{"desk":true},"invited":true}"#);
        own("settings", &mut s, &v(r#"{"pending":{},"invited":false}"#));
        assert_eq!(s, v(r#"{"pins":["ocr"],"pending":{},"invited":false}"#));
        own("settings", &mut s, &Value::Null);
        assert_eq!(s, v(r#"{"pins":["ocr"]}"#));
        let mut p = v(r#"{"fps":60,"game":"D:\\g.exe"}"#);
        own("pacer", &mut p, &Value::Null);
        assert_eq!(p, v(r#"{"fps":60}"#));
        let mut s = v(r#"{"config":{"autoUpload":true,"folder":"D:\\x","ttl":3600},"links":[1]}"#);
        own("share", &mut s, &v(r#"{"config":{"autoUpload":false,"folder":"C:\\y"},"links":[]}"#));
        assert_eq!(s, v(r#"{"config":{"autoUpload":false,"folder":"C:\\y","ttl":3600},"links":[]}"#));
        let mut d = v(r#"{"on":true,"video":"D:\\x.mp4","own":"D:\\x.mp4","tone":"ivory"}"#);
        own("desk", &mut d, &Value::Null);
        assert_eq!(d, v(r#"{"tone":"ivory"}"#));
        let mut c = v(r#"{"replay":true,"watch":true,"mic":1,"fps":30}"#);
        own("clips", &mut c, &v(r#"{"replay":false,"fps":60}"#));
        assert_eq!(c, v(r#"{"replay":false,"fps":30}"#));
        let task = r#"{"enabled":true,"options":{"install":true},"enabledAt":1,"lastRunAt":2,"lastAttemptAt":3,"failures":4,"freq":"daily"}"#;
        let all = v(&format!(r#"{{"tasks":{{"clamav":{task}}},"history":[1]}}"#));
        let mut m = all.clone();
        own("maintenance", &mut m, &all);
        assert_eq!(m, v(r#"{"tasks":{"clamav":{"enabled":true,"freq":"daily"}},"history":[1]}"#));
        // a file that is not as expected breaks nothing
        for mut odd in [v("[1]"), v(r#"{"settings":3,"tasks":[1]}"#)] {
            ["overlay", "maintenance"].iter().for_each(|n| own(n, &mut odd, &v("[2]")));
        }
    }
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
        // the copy that closes writes what it had in memory, and only then the next one brings the new ones in
        std::fs::write(b.join("settings.json"), r#"{"language":"pt-BR","window":[9,9,9,9],"pins":["old"]}"#).unwrap();
        apply(&b);
        let read = |f: &str| serde_json::from_slice::<Value>(&std::fs::read(b.join(f)).unwrap()).unwrap();
        let s = read("settings.json");
        assert_eq!((&s["language"], &s["window"][0], &s["pins"][0], s.get("welcomed")), (&"en-US".into(), &9.into(), &"ocr".into(), None));
        assert_eq!(read("pacer.json")["fps"], 120);
        assert_eq!(read("settings.before")["language"], "pt-BR");
        assert!(!b.join(WAITING).exists() && !b.join("vault.json").exists());
        // a file that another program holds, and that cannot be read, is not taken for one that is not there
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::remove_file(b.join("pacer.before")).ok();
        std::fs::write(b.join("pacer.json"), r#"{"fps":30}"#).unwrap();
        receive(&b, &file).unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(4).open(b.join("pacer.json")).unwrap();
        apply(&b);
        drop(held);
        assert_eq!(read("pacer.json")["fps"], 30);
        std::fs::remove_dir_all(root).unwrap();
    }
}
