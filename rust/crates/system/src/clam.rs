//! ClamAV, when installed: scanning files, its database, and installing it.
use crate::winget::{self, Outcome};
use dh_core::{proc, settings};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const MSI: (&str, &str) = ("https://github.com/Cisco-Talos/clamav/releases/download/clamav-1.5.4/clamav-1.5.4.win.x64.msi", "a025fa23a4b9d64fce448d5a211afcf30dc26ba6528186e6223d1b945f9d95d6");

fn tool(name: &str) -> Option<PathBuf> {
    // only from Program Files: a copy anywhere else could be anyone's
    Some(PathBuf::from(std::env::var_os("ProgramFiles")?).join("ClamAV").join(name)).filter(|p| p.is_file())
}

fn db() -> PathBuf {
    settings::data_dir().join(r"clamav\db")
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
    #[test]
    fn reads_detections() {
        assert_eq!(super::found("C:\\a: b\\X.exe: Win.Test.EICAR_HDB-1 FOUND\r"), Some(("c:\\a: b\\x.exe".into(), "Win.Test.EICAR_HDB-1".into())));
        assert_eq!(super::found("C:\\a: OK"), None);
    }
}
