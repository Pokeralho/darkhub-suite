//! Finds a newer release, downloads its installer, checks it and runs it. Nothing happens before the user asks.
use serde_json::Value;
use std::os::windows::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct New {
    pub version: String,
    pub page: String,
    url: String,
    sha256: String,
    pub size: u64,
}

#[derive(Default)]
pub struct Step {
    pub done: AtomicU64,
    pub cancel: AtomicBool,
}

const REPO: &str = "https://github.com/Pokeralho/darkhub-suite/releases/";
const MAX: u64 = 1 << 30;

/// `1.0.0-alpha.2` comes before `1.0.0`.
fn number(v: &str) -> Option<[u32; 4]> {
    let (v, alpha) = match v.split_once("-alpha.") {
        Some((v, n)) => (v, n.parse().ok()?),
        None => (v, u32::MAX),
    };
    let mut p = v.split('.').map(|n| n.parse().ok());
    let r = [p.next()??, p.next()??, p.next()??, alpha];
    p.next().is_none().then_some(r)
}

/// The newest release that carries `DarkHub-Setup-x.y.z.exe` with its SHA-256, when it is newer than `now`. Test versions are
/// offered only to who already has one.
fn newest(list: &Value, now: &str) -> Option<New> {
    list.as_array()?.iter().filter(|r| r["draft"] != true && (r["prerelease"] != true || now.contains('-'))).filter_map(|r| {
        let page = r["html_url"].as_str().filter(|u| u.starts_with(REPO))?;
        r["assets"].as_array()?.iter().find_map(|a| {
            let v = a["name"].as_str()?.strip_prefix("DarkHub-Setup-")?.strip_suffix(".exe")?;
            let url = a["browser_download_url"].as_str().filter(|u| u.starts_with(REPO))?;
            let sha256 = a["digest"].as_str()?.strip_prefix("sha256:").filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))?;
            Some((number(v)?, New { version: v.into(), page: page.into(), url: url.into(), sha256: sha256.into(), size: a["size"].as_u64()? }))
        })
    }).max_by_key(|r| r.0).filter(|r| number(now).is_some_and(|n| r.0 > n)).map(|r| r.1)
}

pub fn check() -> Result<Option<New>, String> {
    dh_core::web::get_json("https://api.github.com/repos/Pokeralho/darkhub-suite/releases?per_page=30").map(|l| newest(&l, env!("CARGO_PKG_VERSION")))
}

/// What `watch` found, for the window to take.
pub static FOUND: Mutex<Option<New>> = Mutex::new(None);

/// Looks now and then once a day by the clock of the PC, so that the time asleep counts, and again soon when the network was
/// not there. With the window hidden, which gets no frames, a Windows notification tells, once per version.
/// `hidden`: it starts with Windows, when the network takes a while.
pub fn watch(ctx: &eframe::egui::Context, w: Option<crate::shell::Window>, hidden: bool) {
    const DAY: Duration = Duration::from_secs(24 * 3600);
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let (mut told, mut last) = (String::new(), None::<std::time::SystemTime>);
        std::thread::sleep(Duration::from_secs(if hidden { 30 } else { 2 })); // the window comes first
        loop {
            // a clock that went back says nothing: look
            let due = last.is_none_or(|t| t.elapsed().map_or(true, |d| d > DAY));
            let found = if due { check() } else { Ok(None) };
            if due && found.is_ok() {
                last = Some(std::time::SystemTime::now());
            }
            if let Ok(Some(n)) = found {
                if n.version != told && w.is_some_and(|w| !w.visible()) {
                    let t = dh_core::settings::lang();
                    let (title, body) = if t == dh_core::i18n::Lang::Pt { ("Nova versão do DarkHub", "Abra o DarkHub para atualizar para a") } else { ("New version of DarkHub", "Open DarkHub to update to") };
                    dh_core::sys::notify(title, &format!("{body} {}.", n.version), false);
                    told.clone_from(&n.version);
                }
                *FOUND.lock().unwrap_or_else(|e| e.into_inner()) = Some(n);
                ctx.request_repaint_of(eframe::egui::ViewportId::ROOT);
            }
            std::thread::sleep(Duration::from_secs(600));
        }
    });
}

fn folder() -> PathBuf {
    dh_core::settings::data_dir().join("update")
}

/// An update is being downloaded: what is in the folder is needed again.
static WANTED: Mutex<bool> = Mutex::new(false);
/// The installer of the last update is not needed any more. It opens DarkHub before it ends, and its file is in use until then.
pub fn clean() {
    std::thread::spawn(|| {
        for _ in 0..12 {
            {
                let wanted = WANTED.lock().unwrap_or_else(|e| e.into_inner());
                if *wanted || std::fs::remove_dir_all(folder()).is_ok() || !folder().exists() {
                    return;
                }
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    });
}

/// Leaves with the installer running; the caller closes the app. A download that fell goes on from where it was, and one
/// that is complete is not made again. `Err("busy")`: other work started meanwhile, and the installer would wait for it.
pub fn install(n: &New, step: &Step) -> Result<(), String> {
    *WANTED.lock().unwrap_or_else(|e| e.into_inner()) = true;
    let file = folder().join(format!("DarkHub-Setup-{}.exe", n.version));
    if !dh_core::web::sha256_file(&file).is_ok_and(|h| h.eq_ignore_ascii_case(&n.sha256)) {
        dh_core::web::download_long(&n.url, &file, &n.sha256, MAX, &step.cancel, |done, _| step.done.store(done, Relaxed))?;
    }
    step.done.store(n.size, Relaxed);
    if !dh_core::proc::busy().is_empty() {
        return Err("busy".into());
    }
    launch(&file, &n.sha256)
}

/// The folder is the user's, so another program could swap the file while Windows asks for permission: it is held
/// open against writing, renaming and deleting, checked while held, and only let go when the installer is running.
fn launch(file: &std::path::Path, sha256: &str) -> Result<(), String> {
    const FILE_SHARE_READ: u32 = 1;
    let _held = std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(file).map_err(|e| e.to_string())?;
    if !dh_core::web::sha256_file(file).map_err(|e| e.to_string())?.eq_ignore_ascii_case(sha256) {
        return Err("SHA-256".into());
    }
    dh_core::sys::run_admin(file, "--updated --force-run").map_err(|e| if e.code() == windows::Win32::Foundation::ERROR_CANCELLED.to_hresult() { "refused".into() } else { e.message() })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offers_only_a_newer_release_with_its_hash() {
        let r = |v: &str, pre: bool| serde_json::json!({ "prerelease": pre, "html_url": format!("{REPO}tag/v{v}"), "assets": [{ "name": format!("DarkHub-Setup-{v}.exe"), "size": 9, "browser_download_url": format!("{REPO}download/v{v}/x.exe"), "digest": format!("sha256:{}", "a".repeat(64)) }] });
        let mut bad = r("7.0.0", false);
        bad["assets"][0]["digest"] = Value::Null;
        let mut evil = r("8.0.0", false);
        evil["assets"][0]["browser_download_url"] = "https://example.com/x.exe".into();
        let l = Value::Array(vec![r("0.9.7", false), r("1.10.0", false), r("1.9.1", false), r("9.0.0", true), bad, evil]);
        assert_eq!(newest(&l, "1.9.1").unwrap().version, "1.10.0");
        let l2 = Value::Array(vec![r("1.0.0-alpha.2", true), r("1.0.0-alpha.10", true)]);
        assert_eq!(newest(&l2, "1.0.0-alpha.2").unwrap().version, "1.0.0-alpha.10");
        assert!(newest(&l2, "0.9.7").is_none() && newest(&l2, "1.0.0").is_none());
        assert_eq!(newest(&Value::Array(vec![r("1.0.0", false), r("1.0.0-alpha.3", true)]), "1.0.0-alpha.3").unwrap().version, "1.0.0");
        assert!(newest(&l, "1.10.0").is_none() && newest(&Value::Null, "0.1.0").is_none());
    }
    #[test]
    fn a_changed_installer_does_not_run() {
        let f = std::env::temp_dir().join(format!("dh-update-{}.exe", std::process::id()));
        std::fs::write(&f, b"not the published one").unwrap();
        assert_eq!(launch(&f, &"a".repeat(64)), Err("SHA-256".into()));
        std::fs::remove_file(f).unwrap();
    }
}
