//! Isolated files: scrambled so nothing can run them, with what is needed to bring them back exactly.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub original_path: String,
    key: String,
    pub at: i64,
    pub sha256: String,
    pub size: u64,
    pub engine: String,
    pub detection: String,
    /// The mark Windows puts on what came from the internet; it goes back with the file, so SmartScreen still asks.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    zone: String,
    /// Where it was found; not in the record.
    #[serde(skip)]
    dir: PathBuf,
}
impl Item {
    /// Any program of the person can change the records of the old folder: they must not make an administrator write into Windows.
    pub fn needs_another_folder(&self) -> bool {
        self.dir == old() && system_folder(Path::new(&self.original_path))
    }
}

/// The stream of a file that holds that mark.
fn zone(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(":Zone.Identifier");
    s.into()
}

/// Where versions before 1.0.0 kept them.
fn old() -> PathBuf {
    dh_core::settings::data_dir().join("Quarantine")
}
/// Only administrators can change what is in here. Without that right the old place still takes the danger away.
fn dir() -> PathBuf {
    dh_core::sys::admin_dir("Quarantine").unwrap_or_else(|_| old())
}
/// Everything isolated, newest first. Only looks: no folder is made for it.
pub fn all() -> Vec<Item> {
    let there = std::env::var_os("ProgramData").is_some_and(|p| Path::new(&p).join("DarkHub-Quarantine").is_dir());
    let new = there.then(dir).filter(|d| *d != old());
    let mut l: Vec<Item> = new.into_iter().chain([old()]).flat_map(|d| list(&d)).collect();
    l.sort_by_key(|i| std::cmp::Reverse(i.at));
    l
}
pub fn add(file: &Path, engine: &str, detection: &str) -> Result<Item, String> {
    add_to(&dir(), file, engine, detection)
}

fn valid(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn key(hex: &str) -> Option<Vec<u8>> {
    (hex.len() == 64 && hex.is_ascii()).then(|| (0..32).map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()).collect())?
}

/// Copies with every byte mixed with the key; doing it twice gives the original. Returns the hash of what was read
/// and of what was written.
fn mix(from: &mut impl Read, to: &mut impl Write, key: &[u8]) -> std::io::Result<(String, String, u64)> {
    let (mut a, mut b, mut n) = (Sha256::new(), Sha256::new(), 0u64);
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let r = from.read(&mut buf)?;
        if r == 0 {
            return Ok((crate::hex(&a.finalize()), crate::hex(&b.finalize()), n));
        }
        a.update(&buf[..r]);
        for (i, x) in buf[..r].iter_mut().enumerate() {
            *x ^= key[((n + i as u64) % key.len() as u64) as usize];
        }
        b.update(&buf[..r]);
        to.write_all(&buf[..r])?;
        n += r as u64;
    }
}

fn list(dir: &Path) -> Vec<Item> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")).filter_map(|e| serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok()).filter(|i: &Item| valid(&i.id)).map(|i| Item { dir: dir.into(), ..i }).collect()
}

fn add_to(dir: &Path, file: &Path, engine: &str, detection: &str) -> Result<Item, String> {
    let e = |e: std::io::Error| e.to_string();
    std::fs::create_dir_all(dir).map_err(e)?;
    let id = crate::random_hex::<8>().map_err(e)?;
    let k = crate::random_hex::<32>().map_err(e)?;
    let kb = key(&k).ok_or("key")?;
    let q = dir.join(format!("{id}.q"));
    let r = (|| {
        // nobody can change the file between the copy and its removal
        use std::os::windows::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new().read(true).share_mode(1 | 4).open(file).map_err(e)?;
        let mut o = std::fs::File::create_new(&q).map_err(e)?;
        let (sha256, _, size) = mix(&mut f, &mut o, &kb).map_err(e)?;
        o.sync_all().map_err(e)?;
        drop(o);
        // read back before the original goes
        let (_, back, _) = mix(&mut std::fs::File::open(&q).map_err(e)?, &mut std::io::sink(), &kb).map_err(e)?;
        if back != sha256 {
            return Err("copy does not match".into());
        }
        let it = Item { id: id.clone(), original_path: file.display().to_string(), key: k.clone(), at: crate::now(), sha256, size, engine: engine.into(), detection: detection.into(), zone: std::fs::read_to_string(zone(file)).ok().filter(|z| z.len() < 65536).unwrap_or_default(), dir: dir.into() };
        dh_core::settings::write_atomic(&dir.join(format!("{id}.json")), &serde_json::to_vec_pretty(&it).map_err(|e| e.to_string())?).map_err(e)?;
        std::fs::remove_file(file).map_err(e)?;
        Ok(it)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&q);
        let _ = std::fs::remove_file(dir.join(format!("{id}.json")));
    }
    r
}

fn system_folder(p: &Path) -> bool {
    let p = p.to_string_lossy().to_lowercase();
    ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramData"].iter().filter_map(|k| std::env::var(k).ok()).any(|d| Path::new(&p).starts_with(d.to_lowercase()))
}

/// Puts the file back where it was, or into the folder that the person picked; beside it when the name is taken now.
pub fn restore(it: &Item, folder: Option<&Path>) -> Result<PathBuf, String> {
    let e = |e: std::io::Error| e.to_string();
    if !valid(&it.id) {
        return Err("id".into());
    }
    let mut to = PathBuf::from(&it.original_path);
    if !to.is_absolute() || to.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return Err("path".into());
    }
    if let Some(f) = folder {
        to = f.join(to.file_name().ok_or("path")?);
    } else if it.needs_another_folder() {
        return Err("system folder".into());
    }
    let kb = key(&it.key).ok_or("key")?;
    let parent = to.parent().ok_or("path")?;
    std::fs::create_dir_all(parent).map_err(e)?;
    let stem = to.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = to.extension().map(|x| format!(".{}", x.to_string_lossy())).unwrap_or_default();
    let (mut target, mut n) = (to.clone(), 0);
    let mut out = loop {
        match std::fs::File::create_new(&target) {
            Ok(f) => break f,
            Err(x) if x.kind() == std::io::ErrorKind::AlreadyExists && n < 99 => {
                n += 1;
                target = parent.join(format!("{stem} ({n}){ext}"));
            }
            Err(x) => return Err(x.to_string()),
        }
    };
    let q = it.dir.join(format!("{}.q", it.id));
    let r = std::fs::File::open(&q).and_then(|mut f| mix(&mut f, &mut out, &kb)).and_then(|r| out.sync_all().map(|()| r)).map_err(e).and_then(|(_, h, _)| if h == it.sha256 { Ok(()) } else { Err("SHA-256".into()) });
    drop(out);
    if let Err(x) = r {
        let _ = std::fs::remove_file(&target);
        return Err(x);
    }
    // a file that came from the internet must not come back as if it were local
    if !it.zone.is_empty() && let Err(x) = std::fs::write(zone(&target), &it.zone) {
        let _ = std::fs::remove_file(&target);
        return Err(x.to_string());
    }
    delete(it)?;
    Ok(target)
}

pub fn delete(it: &Item) -> Result<(), String> {
    if !valid(&it.id) {
        return Err("id".into());
    }
    for x in ["q", "json"] {
        match std::fs::remove_file(it.dir.join(format!("{}.{x}", it.id))) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn goes_in_scrambled_and_comes_back_equal() {
        let base = std::env::temp_dir().join(format!("dh-q-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let (d, f) = (base.join("q"), base.join("bad.exe"));
        let body: Vec<u8> = (0..3_000_000u32).map(|x| (x % 251) as u8).collect();
        std::fs::write(&f, &body).unwrap();
        std::fs::write(zone(&f), "[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
        let it = add_to(&d, &f, "hash", "Test").unwrap();
        assert!(!f.exists());
        let raw = std::fs::read(d.join(format!("{}.q", it.id))).unwrap();
        assert!(raw.len() == body.len() && raw != body);
        assert_eq!(list(&d).len(), 1);
        // the name is taken now: nothing is overwritten
        std::fs::write(&f, "new").unwrap();
        let back = restore(&list(&d)[0], None).unwrap();
        assert_eq!(std::fs::read(&back).unwrap(), body);
        assert!(std::fs::read_to_string(zone(&back)).unwrap().contains("ZoneId=3"));
        assert_eq!(std::fs::read(&f).unwrap(), b"new");
        assert!(list(&d).is_empty());
        // into a folder that the person picks
        let it = add_to(&d, &back, "hash", "Test").unwrap();
        let back = restore(&it, Some(&base.join("other"))).unwrap();
        assert!(back.starts_with(base.join("other")) && std::fs::read(&back).unwrap() == body && list(&d).is_empty());
        // a damaged copy is not put back
        let it = add_to(&d, &back, "hash", "Test").unwrap();
        std::fs::write(d.join(format!("{}.q", it.id)), "damaged").unwrap();
        assert!(restore(&it, None).is_err() && !back.exists() && list(&d).len() == 1);
        delete(&it).unwrap();
        assert!(list(&d).is_empty());
        std::fs::remove_dir_all(base).unwrap();
    }
    #[test]
    fn a_record_that_anybody_can_change_does_not_write_into_windows() {
        let it = |dir: PathBuf, path: &str| Item { id: "0123456789abcdef".into(), original_path: path.into(), key: String::new(), at: 0, sha256: String::new(), size: 0, engine: String::new(), detection: String::new(), zone: String::new(), dir };
        let windows = format!(r"{}\System32\x.dll", std::env::var("SystemRoot").unwrap());
        assert!(it(old(), &windows).needs_another_folder());
        assert_eq!(restore(&it(old(), &windows), None).unwrap_err(), "system folder");
        assert!(!it(old(), r"C:\Users\a\Downloads\x.exe").needs_another_folder());
        // one that only administrators can change is believed
        assert!(!it(r"C:\ProgramData\DarkHub-Quarantine".into(), &windows).needs_another_folder());
        assert_eq!(restore(&it(old(), r"C:\Users\..\Windows\x"), None).unwrap_err(), "path");
    }
}
