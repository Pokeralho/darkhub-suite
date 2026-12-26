//! Windows Update from the start: its services on and its download folders new. Which services were off is written down,
//! so that it can be put back.
use super::{SERVICES, alone, left_on, lock, windows_dir};
use crate::undo::{self, Set};
use std::path::Path;
use std::time::Duration;

const UNDO: &str = "driver-wu-repair";
/// How Windows ships them: 2 starts by itself, 3 when somebody needs it.
fn usual(service: &str) -> u32 {
    if matches!(service, "cryptsvc" | "dosvc") { 2 } else { 3 }
}
fn ours(s: &Set) -> bool {
    matches!(s, Set::Start { service, start: 4 } if SERVICES.contains(&service.as_str()))
}

/// The services that were off were switched on by the repair, and can be switched off again.
pub fn undoable() -> bool {
    undo::pending(UNDO)
}
pub fn put_back() -> Result<(), String> {
    let _one = alone();
    for s in dh_core::settings::load::<Vec<Set>>(UNDO) {
        if let Set::Start { service, .. } = &s && ours(&s) {
            undo::stop(service);
        }
    }
    undo::revert(UNDO, ours)
}

/// What Windows Update downloaded and its list of what it did. Windows makes both folders again.
const FOLDERS: [&str; 2] = ["SoftwareDistribution", r"System32\catroot2"];
fn aside(windows: &Path) -> Result<(), String> {
    for (n, f) in FOLDERS.iter().enumerate() {
        let (now, old) = (windows.join(f), windows.join(format!("{f}.dh-old")));
        if !now.exists() {
            continue;
        }
        if old.exists() {
            std::fs::remove_dir_all(&old).map_err(|e| format!("{}: {e}", old.display()))?;
        }
        // a service that is closing holds its files for a moment more
        let mut r = Ok(());
        for _ in 0..20 {
            r = std::fs::rename(&now, &old);
            if r.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(if cfg!(test) { 1 } else { 500 }));
        }
        // the second one holds signatures that are checked all the time: when it is in use, the first is what matters
        if n == 0 {
            r.map_err(|e| format!("{f}: {e}"))?;
        }
    }
    Ok(())
}
fn settle(windows: &Path, good: bool) {
    for f in FOLDERS {
        let (now, old) = (windows.join(f), windows.join(format!("{f}.dh-old")));
        if good {
            let _ = std::fs::remove_dir_all(old);
        } else if old.exists() && (!now.exists() || std::fs::remove_dir_all(&now).is_ok()) {
            let _ = std::fs::rename(old, now);
        }
    }
}

pub fn from_zero() -> Result<(), String> {
    let _one = alone();
    if left_on() {
        lock()?; // what is on only for a while is not how the person had it
    }
    let off: Vec<Set> = SERVICES.iter().filter(|s| undo::start_type(s) == Some(4)).map(|s| Set::start(s, usual(s))).collect();
    undo::apply(UNDO, &off)?;
    let stop = || ["wuauserv", "bits", "cryptsvc", "usosvc", "dosvc"].into_iter().for_each(undo::stop);
    let run = || ["cryptsvc", "bits", "wuauserv"].into_iter().try_for_each(|s| undo::run(s).map_err(|e| format!("{s}: {e}")));
    let windows = windows_dir();
    stop();
    let r = aside(&windows).and_then(|()| run());
    if r.is_err() {
        stop();
    }
    settle(&windows, r.is_ok());
    if r.is_err() {
        let _ = run();
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folders_go_aside_and_come_back() {
        let w = std::env::temp_dir().join(format!("dh-wu-{}", std::process::id()));
        for f in ["SoftwareDistribution/Download", "SoftwareDistribution.dh-old/older", "System32/catroot2"] {
            std::fs::create_dir_all(w.join(f)).unwrap();
        }
        let there = |f: &str| w.join(f).exists();
        aside(&w).unwrap();
        assert!(!there("SoftwareDistribution") && there("SoftwareDistribution.dh-old/Download") && !there("SoftwareDistribution.dh-old/older") && there("System32/catroot2.dh-old"));
        std::fs::create_dir_all(w.join("SoftwareDistribution/half")).unwrap();
        settle(&w, false);
        assert!(there("SoftwareDistribution/Download") && !there("SoftwareDistribution/half") && there("System32/catroot2"), "it did not start: everything is as it was");
        aside(&w).unwrap();
        settle(&w, true);
        assert!(!there("SoftwareDistribution.dh-old") && !there("System32/catroot2.dh-old"));
        aside(&w).unwrap(); // nothing to put aside
        std::fs::remove_dir_all(&w).unwrap();
    }
    #[test]
    fn puts_back_only_its_own() {
        assert!(ours(&Set::start("bits", 4)) && !ours(&Set::start("bits", 2)) && !ours(&Set::start("WinDefend", 4)) && !ours(&Set::dword("x", "y", None)));
        assert_eq!(SERVICES.map(usual), [3, 3, 2, 2, 3]);
    }
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_update_from_zero() {
        dh_core::sys::only_in_vm();
        use windows::Win32::System::Services::SERVICE_DISABLED;
        let was = undo::start_type("wuauserv").unwrap();
        undo::stop("wuauserv");
        undo::set_start("wuauserv", SERVICE_DISABLED, false).unwrap();
        let mark = windows_dir().join("SoftwareDistribution").join("dh-mark");
        std::fs::write(&mark, "x").unwrap();
        from_zero().unwrap();
        assert_eq!((undo::start_type("wuauserv"), mark.exists(), undoable(), undo::running("wuauserv")), (Some(3), false, true, true));
        println!("{:?}", dh_optimizer::wintools::diagnose_update());
        put_back().unwrap();
        assert_eq!((undo::start_type("wuauserv"), undoable()), (Some(4), false));
        undo::set_start("wuauserv", windows::Win32::System::Services::SERVICE_START_TYPE(was), false).unwrap();
    }
}
