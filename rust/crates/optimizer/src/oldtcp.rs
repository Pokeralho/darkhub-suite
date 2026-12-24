//! Values that the first versions of DarkHub wrote in the global TCP/IP key, where Windows ignores most of them, without
//! recording anything. Only the exact numbers those versions wrote are removed, and what was removed can be put back.
use crate::engine::{Engine, Setting, Sys, Val};
use dh_core::settings;

const KEY: &str = r"HKLM\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters";
const WROTE: [(&str, u32); 5] = [("TcpAckFrequency", 1), ("TCPNoDelay", 1), ("MaxConnectionsPerServer", 16), ("DefaultTTL", 64), ("TcpMaxDataRetransmissions", 3)];
/// Names of the values removed, in the data folder.
const RECORD: &str = "optimizer-old-tcp";
/// The item whose undo cleaned them in the Electron edition too.
pub const ITEM: &str = "optimizer:advancedNetwork";

fn at(name: &str) -> Setting {
    Setting::Reg { key: KEY.into(), name: name.into() }
}
fn number(v: u32) -> Val {
    Val::Reg { kind: 4, data: v.to_le_bytes().into() }
}

/// Which of them are on this PC with the number DarkHub wrote.
pub fn found(sys: &dyn Sys) -> Vec<&'static str> {
    let on = WROTE.map(|w| at(w.0));
    WROTE.iter().zip(sys.read(&on)).filter(|(w, now)| matches!(now, Ok(Some(v)) if *v == number(w.1))).map(|(w, _)| w.0).collect()
}
/// Removed before and possible to put back.
pub fn removed() -> Vec<String> {
    settings::load(RECORD)
}

pub fn remove(e: &Engine) -> Result<(), String> {
    clean(&*e.sys, removed(), |r| settings::save(RECORD, &r).map_err(|e| e.to_string()))
}
pub fn put_back(e: &Engine) -> Result<(), String> {
    back(&*e.sys, removed(), |r| settings::save(RECORD, &r).map_err(|e| e.to_string()))
}

fn clean(sys: &dyn Sys, mut record: Vec<String>, save: impl Fn(Vec<String>) -> Result<(), String>) -> Result<(), String> {
    let names = found(sys);
    if names.is_empty() {
        return Ok(());
    }
    if !sys.elevated() {
        return Err("administrator".into());
    }
    record.extend(names.iter().filter(|n| !record.iter().any(|r| r == *n)).map(|n| n.to_string()).collect::<Vec<_>>());
    save(record)?;
    names.iter().try_for_each(|n| sys.write(&at(n), None).map_err(|e| format!("{n}: {e}")))?;
    let left = found(sys);
    if left.is_empty() { Ok(()) } else { Err(format!("Windows did not remove {}", left.join(", "))) }
}

fn back(sys: &dyn Sys, record: Vec<String>, save: impl Fn(Vec<String>) -> Result<(), String>) -> Result<(), String> {
    if !sys.elevated() {
        return Err("administrator".into());
    }
    // the record is a file anyone can edit: only the known names, only with the known numbers
    for (name, v) in WROTE.iter().filter(|w| record.iter().any(|r| r == w.0)) {
        // a value that exists by now came from someone else and stays
        if sys.read(&[at(name)]).remove(0)?.is_none() {
            sys.write(&at(name), Some(&number(*v))).map_err(|e| format!("{name}: {e}"))?;
        }
    }
    save(vec![])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::tests::Fake;
    use std::cell::RefCell;

    #[test]
    fn removes_only_what_darkhub_wrote_and_puts_it_back() {
        let f = Fake::new(26100);
        f.put(KEY, "TcpAckFrequency", number(1));
        f.put(KEY, "MaxConnectionsPerServer", number(16));
        f.put(KEY, "DefaultTTL", number(128)); // the user's own
        f.put(KEY, "Hostname", number(1));
        let before = f.w.lock().unwrap().clone();
        let kept = RefCell::new(vec![]);
        let save = |r| { *kept.borrow_mut() = r; Ok(()) };
        assert_eq!(found(&f), ["TcpAckFrequency", "MaxConnectionsPerServer"]);
        assert!(clean(&f, vec![], |_| Err("disk full".into())).is_err());
        assert_eq!(*f.w.lock().unwrap(), before, "no record, no change");
        clean(&f, vec![], save).unwrap();
        assert!(found(&f).is_empty() && f.w.lock().unwrap().values.len() == 2);
        let r = kept.borrow().iter().cloned().chain(["Hostname".into()]).collect();
        back(&f, r, save).unwrap();
        assert_eq!(*f.w.lock().unwrap(), before);
        assert!(kept.borrow().is_empty());
    }
}
