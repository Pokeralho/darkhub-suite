//! ClamAV, when installed: scanning files, its database, and installing it.
use crate::winget::{self, Outcome};
use dh_core::{proc, settings, sys};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

const MSI: (&str, &str) = ("https://github.com/Cisco-Talos/clamav/releases/download/clamav-1.5.4/clamav-1.5.4.win.x64.msi", "a025fa23a4b9d64fce448d5a211afcf30dc26ba6528186e6223d1b945f9d95d6");

fn tool(name: &str) -> Option<PathBuf> {
    // only from Program Files: a copy anywhere else could be anyone's
    Some(PathBuf::from(std::env::var_os("ProgramFiles")?).join("ClamAV").join(name)).filter(|p| p.is_file())
}

fn db() -> PathBuf {
    settings::data_dir().join(r"clamav\db")
}

/// A whole set: the two that `database` asks for are there, and none is empty.
const SETS: [&str; 3] = ["main", "daily", "bytecode"];
fn signatures(d: &Path) -> Vec<PathBuf> {
    SETS.iter().flat_map(|n| ["cvd", "cld"].map(|x| d.join(format!("{n}.{x}")))).filter(|f| std::fs::symlink_metadata(f).is_ok_and(|m| m.is_file() && m.len() > 0)).collect()
}
/// DarkOS comes with the signatures: some 110 MB that do not have to be downloaded again.
fn bring(stop: &AtomicBool) -> bool {
    // maintenance and real time can both ask for an update: the second one finds them there
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(root) = std::env::var_os("ProgramData").map(|d| PathBuf::from(d).join("DarkHub")) else { return false };
    let from = root.join(r"ClamAV\db");
    // who can change a folder above can put another one in its place
    let good = |f: &Path| sys::only_admins_change(f);
    [&*root, &root.join("ClamAV")].into_iter().all(good) && take(&from, &db(), good, stop)
}
/// All of them or none, and only when `to` has none. They keep their dates: `database` says how old they are, and the update follows.
fn take(from: &Path, to: &Path, good: impl Fn(&Path) -> bool, stop: &AtomicBool) -> bool {
    let l = signatures(from);
    let whole = SETS[..2].iter().all(|n| l.iter().any(|f| f.file_stem().is_some_and(|s| s == *n)));
    if !whole || !signatures(to).is_empty() || !good(from) || !l.iter().all(|f| good(f)) {
        return false;
    }
    let new = to.with_file_name(format!("db-{}.part", std::process::id()));
    let copy = || -> std::io::Result<()> {
        std::fs::create_dir_all(&new)?;
        for f in &l {
            // by its content: the original may be read-only, and the update has to change this one
            let (mut a, mut b) = (std::fs::File::open(f)?, std::fs::File::create(new.join(f.file_name().unwrap_or_default()))?);
            let size = a.metadata()?.len();
            let mut done = 0;
            loop {
                if stop.load(Relaxed) {
                    return Err(std::io::ErrorKind::Interrupted.into());
                }
                match std::io::copy(&mut std::io::Read::take(&mut a, 8 << 20), &mut b)? {
                    0 => break,
                    n => done += n,
                }
            }
            if done != size {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            b.set_modified(a.metadata()?.modified()?)?;
        }
        if to.exists() {
            std::fs::remove_dir_all(to)?; // of ours, and with no signatures
        }
        std::fs::rename(&new, to)
    };
    let r = copy();
    if r.is_err() {
        let _ = std::fs::remove_dir_all(&new);
    }
    r.is_ok()
}

pub fn installed() -> bool {
    tool("clamscan.exe").is_some() && tool("freshclam.exe").is_some()
}

/// When the database was last updated; None while it is not complete.
pub fn database() -> Option<i64> {
    let time = |n: &str| ["cvd", "cld"].iter().filter_map(|x| std::fs::metadata(db().join(format!("{n}.{x}"))).ok()?.modified().ok()).max();
    time("main")?;
    let t = time("daily")?;
    // freshclam only touches the files when there is something new; its own check counts as fresh
    let checked = std::fs::metadata(db().join("freshclam.dat")).ok().and_then(|m| m.modified().ok()).unwrap_or(t);
    checked.max(t).duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_millis() as i64)
}

pub fn install(stop: &AtomicBool, line: &mut dyn FnMut(String)) -> Result<Outcome, String> {
    let r = winget::install_msi(MSI.0, MSI.1, stop, line)?;
    if r.good() && !installed() { Err("ClamAV".into()) } else { Ok(r) }
}

pub fn update(stop: &AtomicBool, mut line: impl FnMut(String)) -> Result<(), String> {
    let exe = tool("freshclam.exe").ok_or("ClamAV")?;
    let d = db();
    bring(stop);
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let conf = d.with_file_name("freshclam.conf");
    settings::write_atomic(&conf, format!("DatabaseMirror database.clamav.net\r\nDatabaseDirectory \"{}\"\r\nScriptedUpdates yes\r\nChecks 0\r\n", d.display()).as_bytes()).map_err(|e| e.to_string())?;
    // its settings are in a folder of the person, and they can name programs to start: never as administrator
    let mut c = proc::for_user(exe);
    c.arg(format!("--config-file={}", conf.display())).arg("--stdout");
    let mut last = String::new();
    let r = proc::run(c, None, Duration::from_secs(300), stop, |l| {
        if let Some(l) = winget::shown(&l) {
            last = l.clone();
            line(l);
        }
    });
    match r {
        Ok(r) if r.code == Some(0) && database().is_some() => Ok(()),
        Ok(r) => Err(format!("{} {last} {}", r.code.unwrap_or(-1), r.stderr.trim())),
        Err(proc::Stop::Cancelled) => Err("cancelled".into()),
        Err(proc::Stop::Silent(e) | proc::Stop::NotStarted(e)) => Err(e),
    }
}

fn found(line: &str) -> Option<(String, String)> {
    let (p, d) = line.trim_end().strip_suffix(" FOUND")?.rsplit_once(": ")?;
    Some((p.to_lowercase(), d.into()))
}

/// Infected files among these (path in lower case, what it is).
pub fn scan(files: &[PathBuf], stop: &AtomicBool) -> Result<HashMap<String, String>, String> {
    let exe = tool("clamscan.exe").ok_or("ClamAV")?;
    if database().is_none() {
        return Err("no database".into());
    }
    let mut out = HashMap::new();
    for part in files.chunks(64) {
        let mut c = proc::hidden(&exe);
        proc::gentle(&mut c); // some twenty seconds of a whole core, maybe beside a game
        c.arg(format!("--database={}", db().display())).args(["--infected", "--no-summary", "--stdout", "--max-filesize=512M", "--max-scansize=1024M"]);
        c.args(part.iter().filter(|p| p.is_absolute()).map(|p| Path::new(p)));
        match proc::run(c, None, Duration::from_secs(900), stop, |l| out.extend(found(&l))) {
            Ok(r) if matches!(r.code, Some(0 | 1)) => {}
            Ok(r) => return Err(format!("{} {}", r.code.unwrap_or(-1), r.stderr.trim())),
            Err(proc::Stop::Cancelled) => return Err("cancelled".into()),
            Err(proc::Stop::Silent(e) | proc::Stop::NotStarted(e)) => return Err(e),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// With folders of the test: the signatures of DarkOS are not needed.
    #[test]
    fn the_signatures_of_darkos_come_whole_or_not_at_all() {
        let d = std::env::temp_dir().join(format!("dh-clam-{}", std::process::id()));
        let (from, to) = (d.join("from"), d.join(r"ours\db"));
        std::fs::create_dir_all(&from).unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(60 * 86_400);
        let put = |n: &str, b: &[u8]| {
            std::fs::write(from.join(n), b).unwrap();
            std::fs::File::options().write(true).open(from.join(n)).unwrap().set_modified(old).unwrap();
        };
        let go = |good: &dyn Fn(&Path) -> bool, stop: bool| take(&from, &to, good, &AtomicBool::new(stop));
        let nothing = || !to.exists() && std::fs::read_dir(d.join("ours")).map_or(0, Iterator::count) == 0;
        put("main.cvd", b"main");
        put("notes.txt", b"x");
        assert!(!go(&|_| true, false) && nothing(), "half a set");
        put("daily.cvd", b"");
        assert!(!go(&|_| true, false) && nothing(), "an empty one");
        put("daily.cvd", b"daily");
        let mut p = std::fs::metadata(from.join("daily.cvd")).unwrap().permissions();
        p.set_readonly(true);
        std::fs::set_permissions(from.join("daily.cvd"), p.clone()).unwrap();
        assert!(!go(&sys::only_admins_change, false) && nothing(), "a folder that the person can change");
        assert!(!go(&|f| !f.ends_with("daily.cvd"), false) && nothing(), "one file that others can change");
        assert!(!go(&|_| true, true) && nothing(), "stopped");
        // what an update that failed left there does not count
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(to.join("freshclam.dat"), "x").unwrap();
        assert!(go(&|_| true, false));
        let mut l: Vec<_> = std::fs::read_dir(&to).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        l.sort();
        assert_eq!(l, ["daily.cvd", "main.cvd"]);
        let m = std::fs::metadata(to.join("daily.cvd")).unwrap();
        assert!(!m.permissions().readonly() && m.modified().unwrap().duration_since(old).unwrap_or_default() < Duration::from_secs(3), "the update can change it, and knows that it is old");
        // the ones of the person are never replaced
        std::fs::write(to.join("main.cvd"), "newer").unwrap();
        assert!(!go(&|_| true, false) && std::fs::read(to.join("main.cvd")).unwrap() == b"newer");
        #[allow(clippy::permissions_set_readonly_false)]
        p.set_readonly(false);
        std::fs::set_permissions(from.join("daily.cvd"), p).unwrap();
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn reads_detections() {
        assert_eq!(super::found("C:\\a: b\\X.exe: Win.Test.EICAR_HDB-1 FOUND\r"), Some(("c:\\a: b\\x.exe".into(), "Win.Test.EICAR_HDB-1".into())));
        assert_eq!(super::found("C:\\a: OK"), None);
    }
}
