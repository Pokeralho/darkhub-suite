//! NVIDIA's DLSS files of each game kept at the newest version, the DLSS 5 Autopilot (official release) and the removal of
//! old DarkHub DLSS 5 installs.
use crate::fsx::{self, Res, fail};
use crate::upscale::{self, Get, Known, Want, name_of};
use dh_core::{settings, sys, web};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

pub const OLD_RECORD: &str = "DarkHubDLSS5.json";
const KEPT: &str = ".darkhub-original";
const LOG: &str = "darkhub-dlss-update.json";
const NGX: &str = r"SOFTWARE\NVIDIA Corporation\Global\NGXCore";
static BUSY: Mutex<()> = Mutex::new(());

/// Where the file that the game brought is kept.
pub fn kept(f: &Path) -> PathBuf {
    PathBuf::from(format!("{}{KEPT}", f.display()))
}

/// Newest release of NVIDIA's SDK, as (tag, version).
pub fn latest() -> Res<(String, String)> {
    let v = fsx::github("https://api.github.com/repos/NVIDIA/DLSS/releases/latest")?;
    let tag = v["tag_name"].as_str().unwrap_or("").to_string();
    Ok((tag.clone(), number(&tag)?.into()))
}
/// "v310.9.16" is 310.9.16. The tag goes into a folder and an address: nothing else passes.
fn number(tag: &str) -> Res<&str> {
    tag.strip_prefix('v').filter(|n| n.contains('.') && n.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))).ok_or_else(|| fail("Versão inesperada no repositório da NVIDIA:", "Unexpected version in NVIDIA's repository:").with(tag))
}

fn nvidia(f: &Path) -> bool {
    fsx::is_x64(f) && fsx::signer(f).is_some_and(|s| s == "NVIDIA Corporation")
}

/// NVIDIA's own DLL, downloaded once. The signature is checked every time it is used, not only on download.
pub fn official(tag: &str, name: &str, stop: &AtomicBool, mut say: impl FnMut(u64, u64)) -> Res<PathBuf> {
    number(tag)?;
    let all = settings::data_dir().join("dlss");
    let f = all.join(tag).join(name);
    if f.is_file() && nvidia(&f) {
        return Ok(f);
    }
    web::download(&format!("https://raw.githubusercontent.com/NVIDIA/DLSS/{tag}/lib/Windows_x86_64/rel/{name}"), &f, None, 300 << 20, stop, |n, all| say(n, all.unwrap_or(0))).map_err(|e| fail("O download falhou:", "The download failed:").with(e))?;
    if !nvidia(&f) {
        let _ = std::fs::remove_file(&f);
        return Err(fail("O arquivo baixado não tem a assinatura da NVIDIA e foi descartado:", "The downloaded file is not signed by NVIDIA and was discarded:").with(name));
    }
    // up to 120 MB of each older release
    for e in std::fs::read_dir(all).into_iter().flatten().flatten().filter(|e| e.file_name() != *tag) {
        let _ = std::fs::remove_dir_all(e.path());
    }
    Ok(f)
}

/// Keeps the game's file beside it, once, and swaps in the new one.
/// `ours`: hashes of what DarkHub put here before, when known.
fn swap(file: &Path, new: &Path, ours: &[String]) -> Res<()> {
    let k = kept(file);
    if k.exists() && !ours.is_empty() && web::sha256_file(file).is_ok_and(|now| !ours.contains(&now)) {
        fsx::wipe(&k)?; // an update of the game brought its own file: that is the original now
    }
    let made = !k.exists();
    if made {
        fsx::place(file, &k)?;
        if web::sha256_file(file)? != web::sha256_file(&k)? {
            let _ = fsx::wipe(&k);
            return Err(fail("A cópia de segurança não ficou igual ao original. Nada foi trocado:", "The backup did not match the original. Nothing was replaced:").with(file.display()));
        }
    }
    fsx::step();
    let r = fsx::place(new, file);
    fsx::step();
    if r.is_err() && made {
        let _ = fsx::wipe(&k); // nothing changed: do not claim there is something to restore
    }
    Ok(r?)
}

fn history(dir: &Path) -> Vec<Value> {
    let mut h = std::fs::read(dir.join(LOG)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| v["history"].as_array().cloned()).unwrap_or_default();
    // a store that moves a game keeps the name of its folder: the files are where the log is now
    let name = dir.file_name().unwrap_or_default();
    for u in h.iter_mut().filter_map(|h| h["updated"].as_array_mut()).flatten() {
        let Some(f) = u["file"].as_str().map(PathBuf::from).filter(|f| !fsx::inside(f, dir)) else { continue };
        let parts: Vec<_> = f.components().collect();
        if let Some(n) = parts.iter().rposition(|p| p.as_os_str().eq_ignore_ascii_case(name)) {
            u["file"] = dir.join(parts[n + 1..].iter().collect::<PathBuf>()).display().to_string().into();
        }
    }
    h
}
/// Everything DarkHub ever put at this place: an update that was cut leaves the file of the time before.
fn ours(history: &[Value], file: &Path) -> Vec<String> {
    let f = file.to_string_lossy();
    history.iter().flat_map(|h| h["updated"].as_array().into_iter().flatten()).filter(|u| u["file"].as_str().is_some_and(|x| x.eq_ignore_ascii_case(&f))).filter_map(|u| u["sha256"].as_str().map(String::from)).collect()
}
fn log(dir: &Path, history: &[Value]) -> Res<()> {
    if history.is_empty() {
        return Ok(fsx::wipe(&dir.join(LOG))?);
    }
    Ok(settings::write_atomic(&dir.join(LOG), &serde_json::to_vec_pretty(&serde_json::json!({ "tool": "DarkHub", "history": history })).map_err(|e| e.to_string())?)?)
}
/// What an update that was cut left half written.
fn sweep(dir: &Path) {
    for f in upscale::find(dir, |n| n.starts_with("nvngx_dlss") && n.ends_with(fsx::HALF)) {
        let _ = fsx::wipe(&f);
    }
}

/// Puts NVIDIA's newest files where the game has older ones; `get` brings them. Games with anti-cheat only when `force`.
pub fn update(dir: &Path, force: bool, known: &Known, get: Get) -> Res<usize> {
    let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    if let (Some(a), false) = (fsx::anticheat_near(dir), force) {
        return Err(fail("Este jogo tem anti-cheat, que pode tratar a DLL trocada como trapaça:", "This game has an anti-cheat, which may treat the replaced DLL as cheating:").with(a));
    }
    fsx::close_game(dir)?;
    sweep(dir);
    let mut done = 0;
    let mut h = history(dir);
    let before = h.len();
    let r = upscale::parts(dir).iter().filter(|p| known.behind(p)).try_for_each(|p| {
        let new = get(&Want::Dlss(name_of(&p.file)))?;
        let to = fsx::file_version(&new).unwrap_or_default();
        // a release has one number, but not every file in it is new
        if p.version.as_deref().is_some_and(|v| fsx::older(v, &to)) {
            let was = (h.clone(), ours(&h, &p.file));
            if h.len() == before {
                h.push(serde_json::json!({ "at": chrono::Utc::now().to_rfc3339(), "updated": [] }));
            }
            if let Some(u) = h.last_mut().and_then(|l| l["updated"].as_array_mut()) {
                u.push(serde_json::json!({ "file": p.file, "from": p.version, "to": to, "sha256": web::sha256_file(&new)? }));
            }
            // written first: cut in the middle, the file is still known as ours
            log(dir, &h)?;
            fsx::step();
            if let Err(e) = swap(&p.file, &new, &was.1) {
                h = was.0;
                let _ = log(dir, &h);
                return Err(e);
            }
            done += 1;
        }
        Ok(())
    });
    r.map(|()| done)
}

/// Puts every kept original back. Returns how many, and how many stayed because the game has since brought its own.
pub fn restore(dir: &Path) -> Res<(usize, usize)> {
    let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    fsx::close_game(dir)?;
    sweep(dir);
    let h = history(dir);
    let (mut n, mut newer) = (0, 0);
    // also when the swapped DLL itself is gone
    for f in upscale::find(dir, |n| n.starts_with("nvngx_dlss") && n.ends_with(KEPT)) {
        let game = PathBuf::from(f.to_string_lossy().strip_suffix(KEPT).unwrap_or_default());
        let (put, now) = (ours(&h, &game), web::sha256_file(&game).ok());
        if !put.is_empty() && now.as_ref().is_some_and(|now| !put.contains(now)) {
            // an update of the game replaced our file, and the kept one is older than it; or ours never got there
            let same = web::sha256_file(&f).ok() == now;
            fsx::wipe(&f)?;
            if same { n += 1 } else { newer += 1 }
            continue;
        }
        fsx::step();
        fsx::over(&f, &game)?;
        n += 1;
    }
    let _ = std::fs::remove_file(dir.join(LOG));
    Ok((n, newer))
}

/// How well DLSS 5 neural rendering runs on this card, by generation: 0 no, 1 heavy, 2 moderate, 3 full speed.
pub fn tier(card: &str) -> u8 {
    let up = card.to_uppercase();
    let Some(rest) = up.split("RTX").nth(1) else { return 0 };
    let n: String = rest.trim_start().trim_start_matches("PRO").trim_start().chars().take_while(char::is_ascii_digit).collect();
    match (n.len(), n.bytes().next()) {
        (4, Some(b'5'..=b'9')) => 3,
        (4, Some(b'4')) => 2,
        (4, Some(b'2' | b'3')) => 1,
        _ => 0,
    }
}

// ---------------------------------------------------------------- Autopilot
fn autopilot_exe(d: &Path) -> Option<PathBuf> {
    upscale::find(d, |n| n.starts_with("dlss5") && n.contains("autopilot") && n.ends_with(".exe")).into_iter().next()
}
/// Installed version and its program.
pub fn autopilot() -> Option<(String, PathBuf)> {
    std::fs::read_dir(upscale::admin_dir("Autopilot")?).ok()?.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.path())).filter(|e| e.0 != "new").find_map(|(t, p)| Some((t, autopilot_exe(&p)?)))
}
/// Its files cannot change while it runs.
fn autopilot_closed(d: &Path) -> Res<()> {
    fsx::running_in(d).map_or(Ok(()), |n| Err(fail("Feche o Autopilot antes:", "Close Autopilot first:").with(n)))
}
pub fn autopilot_latest() -> Res<fsx::Asset> {
    fsx::release("https://api.github.com/repos/Kizzuwatnaa/DLSS5-Autopilot/releases/latest", |n| n.to_lowercase().starts_with("dlss5-autopilot-v") && n.to_lowercase().ends_with("-win64.zip"))
}
pub fn autopilot_install(stop: &AtomicBool, mut say: impl FnMut(u64, u64)) -> Res<String> {
    let a = autopilot_latest()?;
    if a.tag.is_empty() || !a.tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.') || a.tag.starts_with('.') {
        return Err(fail("Versão inesperada:", "Unexpected version:").with(a.tag));
    }
    let root = sys::admin_dir("Autopilot")?;
    autopilot_closed(&root)?;
    let zip = root.join("package.zip");
    web::download(&a.url, &zip, Some(&a.sha256), 200 << 20, stop, |n, all| say(n, all.unwrap_or(0))).map_err(|e| fail("O download falhou:", "The download failed:").with(e))?;
    let new = root.join("new");
    let _ = std::fs::remove_dir_all(&new);
    let r = fsx::unpack(&zip, &new);
    let _ = std::fs::remove_file(&zip);
    r?;
    let exe = autopilot_exe(&new).ok_or_else(|| fail("O pacote não tem o programa esperado.", "The package does not have the expected program."))?;
    // checked again before every run
    std::fs::write(new.join("dh-sha256.txt"), web::sha256_file(&exe)?)?;
    for e in std::fs::read_dir(&root)?.flatten().filter(|e| e.path() != new && e.path().is_dir()) {
        std::fs::remove_dir_all(e.path())?;
    }
    std::fs::rename(new, root.join(&a.tag))?;
    // where it was before, any program could change it
    let _ = std::fs::remove_dir_all(settings::data_dir().join("DLSS5-Autopilot"));
    Ok(a.tag)
}
pub fn autopilot_remove() -> Res<()> {
    let Some(root) = upscale::admin_dir("Autopilot") else { return Ok(()) };
    autopilot_closed(&root)?;
    Ok(std::fs::remove_dir_all(root)?)
}
pub fn autopilot_open() -> Res<()> {
    let (tag, exe) = autopilot().ok_or_else(|| fail("O Autopilot não está instalado.", "Autopilot is not installed."))?;
    let was = upscale::admin_dir("Autopilot").and_then(|d| std::fs::read_to_string(d.join(tag).join("dh-sha256.txt")).ok());
    if was.as_deref() != Some(&web::sha256_file(&exe)?) {
        return Err(fail("O programa mudou desde a instalação. Instale de novo.", "The program changed since it was installed. Install it again."));
    }
    dh_core::user::launch(std::process::Command::new(&exe).current_dir(exe.parent().unwrap_or(Path::new("."))))?;
    Ok(())
}

// ------------------------------------------------------- old DLSS 5 installs
/// Takes out what the old install recorded and puts the originals back. What cannot be undone stays recorded.
/// Returns the game files whose copy no longer exists.
pub fn old_remove(dir: &Path) -> Res<Vec<String>> {
    let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    fsx::close_game(dir)?;
    let file = dir.join(OLD_RECORD);
    let mut m: Value = serde_json::from_slice(&std::fs::read(&file)?).map_err(|e| fail("O registro da instalação está danificado:", "The install record is damaged:").with(e))?;
    let rel = |v: &Value| v.as_str().or(v["file"].as_str()).map(String::from);
    let path = |r: &str| Some(dir.join(r.replace('/', "\\"))).filter(|p| fsx::inside(p, dir));
    let list = |v: &Value, k: &str| v[k].as_array().cloned().unwrap_or_default();
    let backup = m["backupDir"].as_str().map(PathBuf::from).filter(|b| fsx::inside(b, dir));
    let mut stuck = vec![];
    for e in list(&m, "injectedFiles") {
        if let Some(p) = rel(&e).as_deref().and_then(path) {
            if std::fs::remove_file(&p).is_err_and(|x| x.kind() != std::io::ErrorKind::NotFound) {
                stuck.push(e);
            }
        }
    }
    let (mut gone, mut lost) = (vec![], vec![]);
    for e in list(&m, "backedUp") {
        let ok = (|| {
            let r = rel(&e)?;
            let (from, to) = (backup.as_ref()?.join(r.replace('/', "\\")), path(&r)?);
            if !fsx::inside(&from, backup.as_ref()?) {
                return None;
            }
            if !from.exists() {
                return Some(false);
            }
            std::fs::create_dir_all(to.parent()?).ok()?;
            fsx::place(&from, &to).ok().map(|_| true)
        })();
        match ok {
            Some(true) => {}
            Some(false) => gone.extend(rel(&e)),
            // without its folder of copies there is nothing to wait for
            None if backup.as_ref().is_none_or(|b| !b.is_dir()) => gone.extend(rel(&e)),
            None => lost.push(e),
        }
    }
    let mut dirs: Vec<String> = list(&m, "createdDirs").iter().filter_map(rel).collect();
    dirs.sort_by_key(|d| std::cmp::Reverse(d.len()));
    for p in dirs.iter().filter_map(|d| path(d)) {
        let _ = std::fs::remove_dir(p); // only goes when empty
    }
    // the old version turned off NVIDIA's signature check for the whole PC
    let mut unsafe_left = false;
    if m["signatureBypass"]["applied"] == true {
        let done = (|| {
            use winreg::enums::*;
            let k = winreg::RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(NGX, KEY_SET_VALUE)?;
            match m["signatureBypass"]["previous"].as_u64() {
                Some(v) => k.set_value("DisableNvidiaSignatureChecks", &(v as u32)),
                None => k.delete_value("DisableNvidiaSignatureChecks"),
            }
        })();
        unsafe_left = done.is_err_and(|e: std::io::Error| e.kind() != std::io::ErrorKind::NotFound);
        if !unsafe_left {
            m["signatureBypass"] = Value::Null;
        }
    }
    if unsafe_left || !stuck.is_empty() || !lost.is_empty() {
        let names = stuck.iter().chain(&lost).filter_map(rel).collect::<Vec<_>>().join(", ");
        m["injectedFiles"] = stuck.into();
        m["backedUp"] = lost.into();
        settings::write_atomic(&file, &serde_json::to_vec_pretty(&m).map_err(|e| e.to_string())?)?;
        return Err(if unsafe_left { fail("A verificação de assinatura da NVIDIA continua desligada no registro do Windows. Repita a remoção.", "NVIDIA's signature check is still turned off in the Windows registry. Repeat the removal.").with(names) } else { fail("Remoção parcial. Feche o jogo e repita. Faltou:", "Partial removal. Close the game and repeat. Left:").with(names) });
    }
    if let Some(b) = backup {
        let _ = std::fs::remove_dir_all(&b);
        let _ = std::fs::remove_dir(dir.join("DLSS5_Backups"));
    }
    std::fs::remove_file(file)?;
    Ok(gone)
}

/// The parts of a 64-bit DLL that DarkHub reads.
#[cfg(test)]
pub fn fake(v: [u32; 4]) -> Vec<u8> {
    let mut b = vec![0u8; 0x40];
    b[..2].copy_from_slice(b"MZ");
    b[0x3c] = 0x40;
    b.extend(b"PE\0\0\x64\x86");
    b.extend([0xbd, 0x04, 0xef, 0xfe]);
    [0x0001_0000, v[0] << 16 | v[1], v[2] << 16 | v[3]].iter().for_each(|n: &u32| b.extend(n.to_le_bytes()));
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsx::temp;
    #[test]
    fn swap_and_restore() {
        let d = temp("dlss");
        let sub = d.join(r"bin\Content");
        std::fs::create_dir_all(&sub).unwrap();
        let f = sub.join("nvngx_dlss.dll");
        let new = d.join("new.bin");
        std::fs::write(&f, b"game").unwrap();
        std::fs::write(&new, b"nvidia 1").unwrap();
        swap(&f, &new, &[]).unwrap();
        std::fs::write(&new, b"nvidia 2").unwrap();
        swap(&f, &new, &[]).unwrap(); // the second update must not take over the original
        assert_eq!(std::fs::read(&f).unwrap(), b"nvidia 2");
        let s = upscale::parts(&d);
        assert!(s.len() == 1 && s[0].kept.is_some() && s[0].kind == upscale::Kind::Dlss);
        assert_eq!(restore(&d).unwrap(), (1, 0));
        assert_eq!(std::fs::read(&f).unwrap(), b"game");
        assert!(upscale::parts(&d)[0].kept.is_none());
        // an update of the game replaced what DarkHub had put: its file is the original now
        swap(&f, &new, &[]).unwrap();
        let put = web::sha256_file(&new).unwrap();
        let log = [serde_json::json!({ "updated": [{ "file": f, "sha256": put }] })];
        assert_eq!(ours(&log, &f), [put.clone()]);
        swap(&f, &new, std::slice::from_ref(&put)).unwrap();
        assert_eq!(std::fs::read(kept(&f)).unwrap(), b"game");
        std::fs::write(&f, b"game 2").unwrap();
        swap(&f, &new, std::slice::from_ref(&put)).unwrap();
        restore(&d).unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"game 2");
        // updated after the last swap: going back would be going back in time
        swap(&f, &new, &[]).unwrap();
        std::fs::write(d.join(LOG), serde_json::json!({ "history": log }).to_string()).unwrap();
        std::fs::write(&f, b"game 3").unwrap();
        assert_eq!(restore(&d).unwrap(), (0, 1));
        assert!(std::fs::read(&f).unwrap() == b"game 3" && !kept(&f).exists());
        // the same after the store moved the game to another disk
        let log = [serde_json::json!({ "updated": [{ "file": Path::new(r"Q:\Games").join(d.file_name().unwrap()).join(r"bin\Content\nvngx_dlss.dll"), "sha256": put }] })];
        std::fs::write(d.join(LOG), serde_json::json!({ "history": log }).to_string()).unwrap();
        assert_eq!(ours(&history(&d), &f), [put.clone()]);
        std::fs::remove_dir_all(d).unwrap();
    }
    /// Only what is older than the file inside the release, and never what OptiScaler alone put there.
    #[test]
    fn an_update_takes_what_is_older_and_comes_back() {
        let (d, dir) = (temp("dlss-up"), temp("dlss-up-new"));
        std::fs::create_dir_all(d.join("bin")).unwrap();
        let (sr, fg) = (d.join(r"bin\nvngx_dlss.dll"), d.join(r"bin\nvngx_dlssg.dll"));
        std::fs::write(&sr, fake([310, 2, 1, 0])).unwrap();
        std::fs::write(&fg, fake([310, 9, 1, 0])).unwrap();
        std::fs::write(dir.join("nvngx_dlss.dll"), fake([310, 9, 16, 0])).unwrap();
        std::fs::write(dir.join("nvngx_dlssg.dll"), fake([310, 9, 1, 0])).unwrap();
        let get = |w: &Want| match w {
            Want::Dlss(n) => Ok(dir.join(n)),
            Want::Opti(_) => panic!("not asked"),
        };
        let k = Known { dlss: upscale::Seen { tag: "v310.9.16".into(), ..Default::default() }, ..Default::default() };
        assert_eq!(update(&d, false, &k, &get).unwrap(), 1);
        assert_eq!((fsx::file_version(&sr), kept(&sr).is_file(), kept(&fg).is_file()), (Some("310.9.16.0".into()), true, false));
        assert_eq!(update(&d, false, &k, &get).unwrap(), 0);
        assert_eq!(restore(&d).unwrap(), (1, 0));
        assert_eq!(fsx::file_version(&sr).as_deref(), Some("310.2.1.0"));
        // DLSS 1 speaks another language, and an anti-cheat is asked about first
        std::fs::write(&sr, fake([1, 0, 13, 0])).unwrap();
        std::fs::remove_file(&fg).unwrap();
        assert_eq!(update(&d, false, &k, &get).unwrap(), 0);
        std::fs::create_dir(d.join("BattlEye")).unwrap();
        std::fs::write(&sr, fake([310, 2, 1, 0])).unwrap();
        assert!(update(&d, false, &k, &get).unwrap_err().detail == "BattlEye" && update(&d, true, &k, &get).unwrap() == 1);
        std::fs::remove_dir_all(d).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
    /// The PC goes off at every step of an update, of a second one, and of the way back.
    #[test]
    fn cut_at_any_moment_the_original_is_not_lost() {
        let d = temp("dlss-cut");
        let (game, v1, v2) = (d.join("game"), d.join("v1"), d.join("v2"));
        let files = ["nvngx_dlss.dll", "nvngx_dlssd.dll", "nvngx_dlssg.dll"];
        let get = |dir: PathBuf| move |w: &Want| match w {
            Want::Dlss(n) => Ok(dir.join(n)),
            Want::Opti(_) => panic!("not asked"),
        };
        let known = |v: &str| Known { dlss: upscale::Seen { tag: format!("v{v}"), ..Default::default() }, ..Default::default() };
        for (dir, v) in [(&v1, 9), (&v2, 11)] {
            std::fs::create_dir_all(dir).unwrap();
            files.iter().for_each(|f| std::fs::write(dir.join(f), [fake([310, v, 1, 0]), f.as_bytes().to_vec()].concat()).unwrap());
        }
        let own = |f: &str| [fake([310, 2, 1, 0]), format!("game {f}").into_bytes()].concat();
        let (one, two) = (|| update(&game, false, &known("310.9.1"), &get(v1.clone())).unwrap(), || update(&game, false, &known("310.11.1"), &get(v2.clone())).unwrap());
        for (what, first, then) in [("update", false, 1), ("second update", true, 2), ("restore", true, 0)] {
            for n in 0.. {
                let _ = std::fs::remove_dir_all(&game);
                std::fs::create_dir_all(&game).unwrap();
                files.iter().for_each(|f| std::fs::write(game.join(f), own(f)).unwrap());
                if first {
                    assert_eq!(one(), 3);
                }
                let cut = fsx::cut::at(n, || match then {
                    0 => _ = restore(&game).unwrap(),
                    1 => _ = one(),
                    _ => _ = two(),
                });
                if n % 2 == 1 {
                    two(); // tried again first
                }
                let _ = restore(&game).unwrap();
                for f in files {
                    assert!(std::fs::read(game.join(f)).unwrap() == own(f), "{what} {n} {f}: {:?}", fsx::file_version(&game.join(f)));
                }
                assert_eq!(std::fs::read_dir(&game).unwrap().count(), 3, "{what} {n}");
                if !cut {
                    assert!(n > 2);
                    break;
                }
            }
        }
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn a_read_only_file_is_changed_and_comes_back_read_only() {
        let d = temp("dlss-ro");
        let (f, new) = (d.join("nvngx_dlss.dll"), d.join("new.bin"));
        std::fs::write(&f, b"game").unwrap();
        std::fs::write(&new, b"nvidia").unwrap();
        let mut p = std::fs::metadata(&f).unwrap().permissions();
        p.set_readonly(true);
        std::fs::set_permissions(&f, p).unwrap();
        swap(&f, &new, &[]).unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"nvidia");
        restore(&d).unwrap();
        assert!(std::fs::read(&f).unwrap() == b"game" && std::fs::metadata(&f).unwrap().permissions().readonly());
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn only_nvidia_signed_files_pass() {
        assert!(!nvidia(Path::new(r"C:\Windows\explorer.exe")));
    }
    /// Downloads about 10 MB from NVIDIA's repository to a temporary folder.
    #[test]
    #[ignore]
    fn real_nvidia_release() {
        let d = temp("nv");
        let (tag, ver) = latest().unwrap();
        let f = d.join("nvngx_dlssg.dll");
        web::download(&format!("https://raw.githubusercontent.com/NVIDIA/DLSS/{tag}/lib/Windows_x86_64/rel/nvngx_dlssg.dll"), &f, None, 300 << 20, &AtomicBool::new(false), |_, _| {}).unwrap();
        let v = fsx::file_version(&f);
        println!("{tag} {v:?} {:?}", fsx::signer(&f));
        assert!(nvidia(&f) && !fsx::older(&v.unwrap(), &ver));
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn tiers() {
        assert_eq!(["NVIDIA GeForce RTX 5090", "NVIDIA GeForce RTX 4060 Ti", "NVIDIA RTX PRO 6000", "GeForce RTX 2070", "GeForce GTX 1080", "Radeon RX 9070"].map(tier), [3, 2, 3, 1, 0, 0]);
    }
    #[test]
    fn old_installs_come_out_and_stay_inside() {
        let d = temp("dlss5");
        let g = d.join("game");
        std::fs::create_dir_all(g.join(r"DLSS5_Backups\1")).unwrap();
        std::fs::create_dir_all(g.join("made")).unwrap();
        std::fs::write(d.join("victim.txt"), b"keep").unwrap();
        std::fs::write(g.join("dxgi.dll"), b"mod").unwrap();
        std::fs::write(g.join(r"DLSS5_Backups\1\dxgi.dll"), b"orig").unwrap();
        let b = g.join(r"DLSS5_Backups\1");
        std::fs::write(g.join(OLD_RECORD), serde_json::json!({"injectedFiles":["dxgi.dll",{"file":"../victim.txt"}],"backedUp":["dxgi.dll"],"createdDirs":["made"],"backupDir":b}).to_string()).unwrap();
        assert!(old_remove(&g).unwrap().is_empty());
        assert_eq!(std::fs::read(g.join("dxgi.dll")).unwrap(), b"orig");
        assert!(d.join("victim.txt").exists() && !g.join("made").exists() && !g.join(OLD_RECORD).exists() && !g.join("DLSS5_Backups").exists());
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    #[ignore = "downloads about 100 MB from NVIDIA: only in the test VM"]
    fn vm_update_an_older_release() {
        dh_core::sys::only_in_vm();
        let d = crate::testing::test_game("dhdlss").parent().unwrap().join(r"Engine\Plugins");
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("nvngx_dlssg.dll");
        std::fs::copy(official("v310.5.0", "nvngx_dlssg.dll", &AtomicBool::new(false), |_, _| {}).map_err(|e| format!("{e:?}")).unwrap(), &f).unwrap();
        std::fs::write(d.join("nvngx_dlss.dll"), b"not a dll").unwrap();
        let (before, game) = (std::fs::read(&f).unwrap(), d.ancestors().nth(2).unwrap());
        let k = upscale::check(&Known::default(), false).0;
        let get = |w: &Want| upscale::supply(w, &AtomicBool::new(false), &|_, _| {});
        println!("{:?}", upscale::parts(game));
        assert_eq!(update(game, false, &k, &get).map_err(|e| format!("{e:?}")).unwrap(), 1);
        println!("{:?}", upscale::parts(game));
        assert!(std::fs::read(&f).unwrap() != before && update(game, false, &k, &get).unwrap() == 0);
        assert_eq!(restore(game).unwrap(), (1, 0));
        assert!(std::fs::read(&f).unwrap() == before && !game.join(LOG).exists() && !kept(&f).exists());
        std::fs::remove_dir_all(game).unwrap();
    }
}
