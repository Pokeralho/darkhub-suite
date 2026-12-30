//! Registry values changed on purpose. What was there goes to a file first; going back puts it there again, only where the
//! value is still the one written here, and takes away the keys that did not exist.
use serde::{Deserialize, Serialize};
use std::io::ErrorKind::NotFound;
use winreg::enums::*;
use winreg::{HKEY, RegKey, RegValue};

/// Not there, or going away this very moment.
fn absent(e: &std::io::Error) -> bool {
    e.kind() == NotFound || e.raw_os_error() == Some(1018) // ERROR_KEY_DELETED
}
pub const DWORD: u32 = REG_DWORD as u32;
pub const BINARY: u32 = REG_BINARY as u32;
/// Type and bytes, exactly as stored.
pub type Raw = (u32, Vec<u8>);

pub fn dword(v: u32) -> Raw {
    (DWORD, v.to_le_bytes().to_vec())
}
/// A number, however it was stored: the masks of Windows may be bytes, 32 or 64 bits.
pub fn number(v: &Raw) -> Option<u64> {
    if ![DWORD, BINARY, REG_QWORD as u32].contains(&v.0) || v.1.is_empty() || v.1.len() > 8 {
        return None;
    }
    let mut b = [0; 8];
    b[..v.1.len()].copy_from_slice(&v.1);
    Some(u64::from_le_bytes(b))
}

/// Where the paths begin: the machine, or the key of a test.
#[derive(Clone)]
pub struct Root {
    hive: HKEY,
    below: String,
}
// only one of the two fixed handles of Windows
unsafe impl Send for Root {}
unsafe impl Sync for Root {}

#[derive(Clone, Debug, PartialEq)]
pub struct Want {
    pub path: String,
    pub name: String,
    pub value: Raw,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    pub path: String,
    pub name: String,
    /// `None`: the value did not exist.
    pub was: Option<Raw>,
    pub wrote: Raw,
    /// Keys that did not exist, the outer one first.
    pub made: Vec<String>,
    /// Seconds since 1970.
    pub at: u64,
}
impl Kept {
    fn at(&self, path: &str, name: &str) -> bool {
        self.path.eq_ignore_ascii_case(path) && self.name.eq_ignore_ascii_case(name)
    }
}

impl Root {
    pub fn machine() -> Self {
        Self { hive: HKEY_LOCAL_MACHINE, below: String::new() }
    }
    #[cfg(any(test, debug_assertions))]
    pub fn test(name: &str) -> Self {
        Self { hive: HKEY_CURRENT_USER, below: format!(r"Software\DarkHubNativeTest{}{name}\", std::process::id()) }
    }
    #[cfg(test)]
    pub fn delete(&self) {
        let _ = RegKey::predef(self.hive).delete_subkey_all(self.below.trim_end_matches('\\'));
    }
    fn full(&self, path: &str) -> String {
        format!("{}{path}", self.below)
    }
    fn open(&self, path: &str, access: u32) -> Result<Option<RegKey>, String> {
        match RegKey::predef(self.hive).open_subkey_with_flags(self.full(path), access) {
            Ok(k) => Ok(Some(k)),
            Err(e) if absent(&e) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
    pub fn get(&self, path: &str, name: &str) -> Result<Option<Raw>, String> {
        let Some(k) = self.open(path, KEY_READ)? else { return Ok(None) };
        match k.get_raw_value(name) {
            Ok(v) => Ok(Some((v.vtype as u32, v.bytes))),
            Err(e) if absent(&e) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
    fn set(&self, path: &str, name: &str, v: Option<&Raw>) -> Result<(), String> {
        let r = match v {
            Some((kind, bytes)) => {
                // any of them: what was there goes back as it was
                let all = [REG_NONE, REG_SZ, REG_EXPAND_SZ, REG_BINARY, REG_DWORD, REG_DWORD_BIG_ENDIAN, REG_LINK, REG_MULTI_SZ, REG_RESOURCE_LIST, REG_FULL_RESOURCE_DESCRIPTOR, REG_RESOURCE_REQUIREMENTS_LIST, REG_QWORD];
                let vtype = all.into_iter().find(|t| t.clone() as u32 == *kind).ok_or("unknown type")?;
                RegKey::predef(self.hive).create_subkey(self.full(path)).and_then(|k| k.0.set_raw_value(name, &RegValue { bytes: bytes.clone(), vtype }))
            }
            None => match self.open(path, KEY_SET_VALUE)?.map_or(Ok(()), |k| k.delete_value(name)) {
                Err(e) if absent(&e) => Ok(()),
                r => r,
            },
        };
        r.map_err(|e| e.to_string())
    }
    /// Which keys of this path are missing, the outer one first.
    fn missing(&self, path: &str) -> Result<Vec<String>, String> {
        let mut l = vec![];
        for end in path.match_indices('\\').map(|x| x.0).chain([path.len()]) {
            if !l.is_empty() || self.open(&path[..end], KEY_READ)?.is_none() {
                l.push(path[..end].to_string());
            }
        }
        Ok(l)
    }
    fn drop_if_empty(&self, path: &str) {
        if let Ok(Some(k)) = self.open(path, KEY_READ) && let Ok(i) = k.query_info() && i.sub_keys == 0 && i.values == 0 {
            let _ = RegKey::predef(self.hive).delete_subkey(self.full(path)); // an empty key that stays changes nothing
        }
    }

    /// Makes the changes that are not so already. `Ok` only after reading each one back; on an error, none of them stays.
    pub fn apply(&self, file: &str, wants: &[Want]) -> Result<(), String> {
        let old: Vec<Kept> = dh_core::settings::load(file);
        let mut kept = old.clone();
        let mut todo = vec![];
        for w in wants {
            let now = self.get(&w.path, &w.name)?;
            if now.as_ref() == Some(&w.value) {
                continue;
            }
            let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            match kept.iter_mut().find(|k| k.at(&w.path, &w.name)) {
                // still the value written here: the first one is the one to go back to
                Some(k) if now.as_ref() == Some(&k.wrote) => (k.wrote, k.at) = (w.value.clone(), at),
                Some(k) => (k.was, k.wrote, k.at) = (now.clone(), w.value.clone(), at),
                None => kept.push(Kept { path: w.path.clone(), name: w.name.clone(), was: now.clone(), wrote: w.value.clone(), made: self.missing(&w.path)?, at }),
            }
            todo.push((w, now));
        }
        if todo.is_empty() {
            return Ok(());
        }
        dh_core::settings::save(file, &kept).map_err(|e| e.to_string())?;
        let r = todo.iter().try_for_each(|(w, _)| {
            self.set(&w.path, &w.name, Some(&w.value))?;
            if self.get(&w.path, &w.name)?.as_ref() == Some(&w.value) { Ok(()) } else { Err(format!("{}: the value did not stay", w.name)) }
        });
        if r.is_err() {
            let undone = todo.iter().map(|(w, now)| self.get(&w.path, &w.name).is_ok_and(|v| v.as_ref() != Some(&w.value)) || self.set(&w.path, &w.name, now.as_ref()).is_ok()).fold(true, |a, b| a && b);
            for m in kept.iter().filter(|k| !old.iter().any(|o| o.at(&k.path, &k.name))).flat_map(|k| k.made.iter().rev()) {
                self.drop_if_empty(m);
            }
            if undone {
                let _ = dh_core::settings::save(file, &old); // the longer list only names values that are not there any more
            }
        }
        r
    }
    /// Puts back what `which` says. What fails stays in the file for another try. Any program of the person can write that file
    /// and this runs as administrator: a place that `ours` does not know is dropped without touching it.
    pub fn back(&self, file: &str, ours: impl Fn(&Kept) -> bool, which: impl Fn(&Kept) -> bool) -> Result<(), String> {
        let mut why = vec![];
        let mut kept: Vec<Kept> = dh_core::settings::load(file);
        let mut made: Vec<String> = vec![];
        kept.retain(|k| {
            if !ours(k) {
                return false;
            }
            if !which(k) {
                return true;
            }
            let r = self.get(&k.path, &k.name).and_then(|now| {
                // somebody changed it since: it is theirs now
                if now.as_ref() != Some(&k.wrote) { Ok(()) } else { self.set(&k.path, &k.name, k.was.as_ref()) }
            });
            match r {
                Ok(()) => {
                    made.extend(k.made.iter().filter(|m| k.path.starts_with(m.as_str())).cloned());
                    false
                }
                Err(e) => {
                    why.push(format!("{}: {e}", k.name));
                    true
                }
            }
        });
        made.sort_by_key(|m| std::cmp::Reverse(m.len()));
        made.dedup();
        for m in &made {
            self.drop_if_empty(m);
        }
        // another change below the same key goes back later: it is the one that takes the key away then
        for k in &mut kept {
            let more: Vec<String> = made.iter().filter(|m| k.path.starts_with(m.as_str()) && !k.made.contains(m)).cloned().collect();
            k.made.extend(more);
        }
        dh_core::settings::save(file, &kept).map_err(|e| e.to_string())?;
        if why.is_empty() { Ok(()) } else { Err(why.join("; ")) }
    }
}
pub fn kept(file: &str) -> Vec<Kept> {
    dh_core::settings::load(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn want(path: &str, name: &str, v: u32) -> Want {
        Want { path: path.into(), name: name.into(), value: dword(v) }
    }
    #[test]
    fn numbers_of_every_shape() {
        assert_eq!([(DWORD, vec![4, 0, 0, 0]), (BINARY, vec![0, 1]), (REG_QWORD as u32, vec![0, 0, 0, 0, 1, 0, 0, 0]), (BINARY, vec![]), (1, vec![1])].map(|v| number(&v)), [Some(4), Some(256), Some(1 << 32), None, None]);
    }
    #[test]
    fn goes_back_exactly() {
        let (r, file) = (Root::test("reg"), "test-reg");
        r.set("A", "old", Some(&(BINARY, vec![1, 2, 3]))).unwrap();
        assert_eq!(r.missing(r"A\B\C").unwrap(), [r"A\B", r"A\B\C"]);
        r.apply(file, &[want("A", "old", 1), want(r"A\B\C", "new", 2), want(r"A\B\C", "other", 5)]).unwrap();
        r.apply(file, &[want(r"A\B\C", "new", 3)]).unwrap();
        let n = |p: &str, v: &str| r.get(p, v).unwrap().as_ref().and_then(number);
        assert_eq!((n("A", "old"), n(r"A\B\C", "new"), n(r"A\B\C", "other")), (Some(1), Some(3), Some(5)));
        // one at a time: the key stays while another value of ours is in it
        r.back(file, |_| true, |k| k.name == "new").unwrap();
        assert_eq!((n(r"A\B\C", "new"), n(r"A\B\C", "other"), kept(file).len()), (None, Some(5), 2));
        r.back(file, |_| true, |_| true).unwrap();
        assert!(r.open(r"A\B", KEY_READ).unwrap().is_none(), "the keys made here are gone");
        assert_eq!((r.get("A", "old").unwrap(), kept(file)), (Some((BINARY, vec![1, 2, 3])), vec![]));
        r.delete();
    }
    #[test]
    fn a_text_comes_back_as_a_text() {
        let (r, file) = (Root::test("text"), "test-text");
        let text = (REG_SZ as u32, vec![b'3', 0, 0, 0]);
        r.set("K", "a", Some(&text)).unwrap();
        r.apply(file, &[want("K", "a", 3)]).unwrap();
        r.back(file, |_| true, |_| true).unwrap();
        assert_eq!((r.get("K", "a").unwrap(), kept(file).len()), (Some(text), 0));
        r.delete();
    }
    #[test]
    fn a_failure_half_way_changes_nothing() {
        let (r, file) = (Root::test("half"), "test-half");
        r.set("K", "b", Some(&dword(7))).unwrap();
        r.apply(file, &[want("K", "a", 1)]).unwrap();
        let before = kept(file);
        // Windows has no type 99
        let bad = Want { path: r"K\New".into(), name: "c".into(), value: (99, vec![1]) };
        assert!(r.apply(file, &[want("K", "a", 2), want("K", "b", 2), want(r"K\New", "d", 2), bad]).is_err());
        assert_eq!((r.get("K", "a").unwrap(), r.get("K", "b").unwrap(), kept(file)), (Some(dword(1)), Some(dword(7)), before));
        assert!(r.open(r"K\New", KEY_READ).unwrap().is_none());
        r.back(file, |_| true, |_| true).unwrap();
        assert_eq!(r.get("K", "a").unwrap(), None);
        r.delete();
    }
    #[test]
    fn what_somebody_else_wrote_stays() {
        let (r, file) = (Root::test("theirs"), "test-theirs");
        r.apply(file, &[want("K", "a", 1), want("K", "b", 1)]).unwrap();
        r.set("K", "a", Some(&dword(9))).unwrap();
        r.back(file, |_| true, |_| true).unwrap();
        assert_eq!((r.get("K", "a").unwrap(), r.get("K", "b").unwrap()), (Some(dword(9)), None));
        // a place that is not one of ours is never touched, and its line is forgotten
        r.apply(file, &[want("K", "b", 1)]).unwrap();
        r.back(file, |_| false, |_| true).unwrap();
        assert_eq!((r.get("K", "b").unwrap(), kept(file).len()), (Some(dword(1)), 0));
        r.delete();
    }
}
