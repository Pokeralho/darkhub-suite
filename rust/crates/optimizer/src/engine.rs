//! Applies and undoes catalogue items. What was there before is written to the journal *before* anything changes, one entry per
//! setting; an entry lists the items that use the setting, so undoing one item never undoes a piece another one still needs.
//! What Ultra Low Latency sets for a while goes on top of an Optimizer entry instead of replacing it: turning it off gives back
//! what the Optimizer had set.
use crate::catalog::{Catalog, Facts, Item, Want};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// A value with nothing lost: registry type and bytes, or the text of a piece.
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(untagged)]
pub enum Val {
    Reg { kind: u32, data: Vec<u8> },
    Text(String),
}

#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Debug)]
#[serde(untagged)]
pub enum Setting {
    Reg { key: String, name: String },
    Piece(String),
}

impl std::fmt::Display for Setting {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Setting::Reg { key, name } => write!(f, "{key}\\{}", if name.is_empty() { "(default)" } else { name }),
            Setting::Piece(p) => f.write_str(p),
        }
    }
}

pub type Read = Result<Option<Val>, String>;

/// The system behind the engine; the tests put a pretend one here.
pub trait Sys: Send + Sync {
    /// `Ok(None)`: a registry value that does not exist, or a piece this PC does not have.
    fn read(&self, on: &[Setting]) -> Vec<Read>;
    /// `None` removes a registry value.
    fn write(&self, on: &Setting, to: Option<&Val>) -> Result<(), String>;
    fn key_exists(&self, key: &str) -> Result<bool, String>;
    /// Removes the key when nothing is left in it.
    fn drop_empty_key(&self, key: &str) -> Result<(), String>;
    fn delete_tree(&self, key: &str) -> Result<(), String>;
    /// Makes the running session follow what was written ("mouse", "keyboard"...).
    fn live(&self, what: &str) -> Result<(), String>;
    fn facts(&self) -> Facts;
    fn elevated(&self) -> bool;
    /// The recorded power plan was deleted since then: it cannot come back.
    fn plan_gone(&self, _plan: &str) -> bool {
        false
    }
    /// The person at the desktop and the account DarkHub runs as, when they are not the same.
    fn accounts(&self) -> Option<[String; 2]> {
        None
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Entry {
    pub on: Setting,
    pub prev: Option<Val>,
    /// Topmost registry key that had to be created.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made: Option<String>,
    pub want: Val,
    pub owners: Vec<String>,
}

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
#[serde(default)]
pub struct Journal {
    /// The Electron edition's undo records were already read.
    pub imported: bool,
    /// When the Electron edition saved the Ultra Low Latency record that was already read (ms).
    #[serde(skip_serializing_if = "is_zero")]
    pub ultra: u64,
    pub entries: Vec<Entry>,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl Journal {
    /// The entry in force: the last one for the setting.
    fn at(&mut self, on: &Setting) -> Option<&mut Entry> {
        self.entries.iter_mut().rfind(|e| same(&e.on, on))
    }
    pub fn owned<'a>(&'a self, item: &'a str) -> impl Iterator<Item = &'a Entry> {
        self.entries.iter().filter(move |e| !elsewhere(&e.on) && e.owners.iter().any(|o| o == item))
    }
    /// `HKCU` in the file is of the account that has the file. In memory it is of the person at the desktop (`here`), whatever
    /// account DarkHub runs as (`there`), and what belongs to any other one carries its number.
    fn readdress(&mut self, here: &str, there: &str) {
        const LOCAL: &str = "deny:%LOCALAPPDATA%\\";
        let heads = [(r"HKCU\".to_string(), format!(r"HKU\{there}\")), (format!(r"HKU\{here}\"), r"HKCU\".into()), (LOCAL.into(), format!(r"deny:{there}\")), (format!(r"deny:{here}\"), LOCAL.into())];
        let turn = |s: &mut String| {
            if let Some((a, b)) = heads.iter().find(|(a, _)| s.get(..a.len()).is_some_and(|h| h.eq_ignore_ascii_case(a))) {
                s.replace_range(..a.len(), b);
            }
        };
        for e in &mut self.entries {
            match &mut e.on {
                Setting::Reg { key, .. } => turn(key),
                Setting::Piece(p) => turn(p),
            }
            if let Some(m) = &mut e.made {
                turn(m);
            }
        }
    }
}

/// Of an account that is not the one at the desktop: it waits until that person is.
fn elsewhere(on: &Setting) -> bool {
    match on {
        Setting::Reg { key, .. } => key.get(..8).is_some_and(|h| h.eq_ignore_ascii_case(r"HKU\S-1-")),
        Setting::Piece(p) => p.starts_with("deny:S-1-"),
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    On,
    /// Some of the settings: how many, of how many.
    Partial(usize, usize),
    Off,
    /// Could not be read; why.
    Unknown(String),
    /// Does not apply to this PC (other graphics card, other Windows version, service not installed).
    Absent,
    /// Runs once, has no state.
    Action,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Status {
    pub state: State,
    /// DarkHub recorded what was there before.
    pub ours: bool,
    /// Another applied item that already set all of this.
    pub by: Option<String>,
    /// Without a record, the values of a standard Windows are known.
    pub usual: bool,
}

#[derive(Default, Debug, Clone, PartialEq)]
pub struct Outcome {
    pub changed: usize,
    /// Setting and what went wrong.
    pub failed: Vec<(String, String)>,
    /// Applied, but something only follows after signing in again.
    pub later: bool,
}

pub struct Engine {
    pub cat: &'static Catalog,
    pub sys: Box<dyn Sys>,
    file: PathBuf,
    journal: Mutex<Journal>,
    /// One change at a time: two pages share the engine.
    turn: Mutex<()>,
    /// The journal file could not be read and was set aside.
    pub broken: bool,
    /// The journal is there but could not be read: nothing may change, or the way back would be replaced.
    pub unread: bool,
    /// Another copy of DarkHub holds the journal: this one only reads.
    pub other_open: bool,
}

fn same(a: &Setting, b: &Setting) -> bool {
    match (a, b) {
        (Setting::Reg { key: a, name: x }, Setting::Reg { key: b, name: y }) => a.eq_ignore_ascii_case(b) && x.eq_ignore_ascii_case(y),
        (Setting::Piece(a), Setting::Piece(b)) => a == b,
        _ => false,
    }
}

pub fn wide(b: &[u8]) -> Vec<u16> {
    let w: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    let end = w.iter().position(|c| *c == 0).unwrap_or(w.len());
    w[..end].to_vec()
}

/// Is the setting as asked? Text ignores plain/expandable; a number stored as text is not the number.
pub fn meets(on: &Setting, to: &Val, now: &Val) -> bool {
    match (to, now) {
        (Val::Reg { kind: a, data: x }, Val::Reg { kind: b, data: y }) => {
            let text = |k: u32| k == 1 || k == 2;
            if text(*a) && text(*b) { wide(x) == wide(y) } else { a == b && x == y }
        }
        (Val::Text(to), Val::Text(now)) => {
            let Setting::Piece(p) = on else { return false };
            match p.split(':').next().unwrap_or(p) {
                // start type and delayed start; running or stopped does not count
                "service" => to.split('|').zip(now.split('|')).take(2).all(|(a, b)| a == b),
                "power" => crate::win::plan_is(to, now),
                // odd: off for the user or for the system
                "lastaccess" => to == now || to.parse::<u32>().is_ok_and(|v| v & 1 == 1) && now.parse::<u32>().is_ok_and(|v| v & 1 == 1),
                "feature" => to == now || to.starts_with("Dis") && now.starts_with("Dis"),
                // the policy exists or not; its name already says for which program
                "qos" => to.is_empty() == now.is_empty(),
                _ => to.eq_ignore_ascii_case(now),
            }
        }
        _ => false,
    }
}

impl Engine {
    pub fn new(cat: &'static Catalog, sys: Box<dyn Sys>, file: PathBuf) -> Self {
        let (mut broken, mut unread) = (false, false);
        let mut journal = match dh_core::settings::read(&file) {
            Ok(Some(b)) => serde_json::from_slice(&b).unwrap_or_else(|_| {
                broken = true;
                let _ = std::fs::rename(&file, file.with_extension("broken"));
                Journal::default()
            }),
            Ok(None) => Journal::default(),
            Err(_) => {
                unread = true;
                Journal::default()
            }
        };
        if let Some([here, there]) = sys.accounts() {
            journal.readdress(&here, &there);
        }
        Self { cat, sys, file, journal: Mutex::new(journal), turn: Mutex::default(), broken, unread, other_open: false }
    }

    fn journal(&self) -> MutexGuard<'_, Journal> {
        self.journal.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Without the records nothing may change: not even back to the Windows default, that another item may be using.
    fn may_write(&self) -> Result<(), String> {
        if self.unread {
            return Err("the journal could not be read".into());
        }
        if self.other_open {
            return Err("another DarkHub window is open".into());
        }
        Ok(())
    }

    fn save(&self, j: &Journal) -> Result<(), String> {
        self.may_write()?;
        let mut j = std::borrow::Cow::Borrowed(j);
        if let Some([here, there]) = self.sys.accounts() {
            j.to_mut().readdress(&there, &here);
        }
        let b = serde_json::to_vec_pretty(&*j).map_err(|e| e.to_string())?;
        dh_core::settings::write_atomic(&self.file, &b).map_err(|e| format!("{}: {e}", self.file.display()))
    }

    /// Adds records that came from the Electron edition, once. Settings already recorded here win.
    pub fn import(&self, read: impl FnOnce() -> Vec<Entry>) -> Result<usize, String> {
        let mut j = self.journal();
        if j.imported {
            return Ok(0);
        }
        let n = self.adopt(&mut j, read());
        j.imported = true;
        self.save(&j).map(|()| n)
    }

    /// What the Electron edition left on when it was closed or replaced with Ultra Low Latency on: it is given back like after
    /// a crash of this one. Its file stays where it is, so each record counts once.
    pub fn import_ultra(&self, saved: u64, read: impl FnOnce() -> Vec<Entry>) -> Result<usize, String> {
        if saved == 0 || self.journal().ultra == saved {
            return Ok(0);
        }
        let new = read().into_iter().filter(|e| e.owners.iter().all(|o| o.starts_with(TEMPORARY))).collect();
        let mut j = self.journal();
        let n = self.adopt(&mut j, new);
        j.ultra = saved;
        self.save(&j).map(|()| n)
    }

    /// What another edition wrote is, like the file, of the account DarkHub runs as.
    fn adopt(&self, j: &mut Journal, mut new: Vec<Entry>) -> usize {
        new.retain(|e| self.cat.may_touch(&e.on) && !e.owners.is_empty());
        let mut new = Journal { entries: new, ..Default::default() };
        if let Some([here, there]) = self.sys.accounts() {
            new.readdress(&here, &there);
        }
        let before = j.entries.len();
        for e in new.entries {
            if j.at(&e.on).is_none() {
                j.entries.push(e);
            }
        }
        j.entries.len() - before
    }

    /// Items with something to undo, newest first.
    pub fn applied(&self) -> Vec<String> {
        let j = self.journal();
        let mut seen = HashSet::new();
        j.entries.iter().rev().filter(|e| !elsewhere(&e.on)).flat_map(|e| &e.owners).filter(|o| seen.insert(o.as_str())).cloned().collect()
    }

    /// Reads the state of every item. `fast` leaves out what needs PowerShell: those items come back as `Unknown("")`.
    pub fn status(&self, fast: bool) -> HashMap<String, Status> {
        self.status_for(&self.cat.items.iter().collect::<Vec<_>>(), &self.sys.facts(), fast)
    }

    /// The same for some items.
    pub fn status_for(&self, items: &[&Item], facts: &Facts, fast: bool) -> HashMap<String, Status> {
        let plans: Vec<(&Item, Vec<Want>)> = items.iter().map(|i| (*i, if i.action { vec![] } else { self.cat.wants(i, facts, &*self.sys) })).collect();
        let mut all: Vec<Setting> = plans.iter().flat_map(|(_, w)| w.iter().map(|w| w.on.clone())).collect();
        let mut seen = HashSet::new();
        all.retain(|s| seen.insert(s.clone()) && !(fast && crate::win::slow(s)));
        let now: HashMap<Setting, Read> = all.iter().cloned().zip(self.sys.read(&all)).collect();
        let j = self.journal();
        plans.into_iter().map(|(item, wants)| (item.id.clone(), judge(item, &wants, &now, &j))).collect()
    }

    pub fn status_of(&self, id: &str) -> Option<Status> {
        self.status_for(&[self.cat.get(id)?], &self.sys.facts(), false).remove(id)
    }

    /// The items that share a setting with one of these, themselves included: their states change together.
    pub fn near(&self, ids: &[&str], facts: &Facts) -> Vec<&'static Item> {
        let on = |i: &Item| self.cat.wants(i, facts, &*self.sys).into_iter().map(|w| w.on);
        let these: Vec<Setting> = ids.iter().filter_map(|id| self.cat.get(id)).flat_map(on).collect();
        self.cat.items.iter().filter(|i| !i.action && (ids.contains(&i.id.as_str()) || on(i).any(|s| these.iter().any(|x| same(x, &s))))).collect()
    }

    pub fn holds(&self, owner: &str) -> bool {
        self.journal().owned(owner).next().is_some()
    }

    /// Owners that start with `prefix`, oldest first.
    pub fn owners(&self, prefix: &str) -> Vec<String> {
        self.applied().into_iter().rev().filter(|o| o.starts_with(prefix)).collect()
    }

    /// What was recorded for the owner's settings: setting, previous value, value set.
    pub fn records(&self, owner: &str) -> Vec<(Setting, Option<Val>, Val)> {
        self.journal().owned(owner).map(|e| (e.on.clone(), e.prev.clone(), e.want.clone())).collect()
    }

    /// Sets everything a catalogue item asks for.
    pub fn apply(&self, id: &str) -> Result<Outcome, String> {
        let item = self.cat.get(id).ok_or("unknown item")?;
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let facts = self.sys.facts();
        let wants = self.cat.wants(item, &facts, &*self.sys);
        let mut gone = vec![];
        for c in item.conflicts.iter().filter_map(|c| self.cat.get(c)).filter(|c| self.holds(&c.id)) {
            self.undo_now(&c.id)?;
            gone.push(c);
        }
        let mut out = match self.set(id, wants, !item.services.is_empty()) {
            Ok(out) => out,
            Err(mut why) => {
                // the new one is not on: the one that gave way to it comes back
                for c in gone {
                    if let Err(e) = self.set(&c.id, self.cat.wants(c, &facts, &*self.sys), !c.services.is_empty()) {
                        why += &format!(". Not restored: {}: {e}", c.id);
                    }
                }
                return Err(why);
            }
        };
        out.later = self.live(item);
        Ok(out)
    }

    /// The same for settings that are not in the catalogue (DNS, graphics preference, Ultra Low Latency), under a name of their own.
    pub fn apply_as(&self, owner: &str, wants: Vec<Want>) -> Result<Outcome, String> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(w) = wants.iter().find(|w| !self.cat.may_touch(&w.on)) {
            return Err(format!("{}: not a setting of the Optimizer", w.on));
        }
        self.set(owner, wants, false)
    }

    /// Sets and reads back. All or nothing: when a part fails, what was already set goes back. With `keep`, the parts
    /// Windows accepted stay and the refused ones are reported.
    fn set(&self, id: &str, wants: Vec<Want>, keep: bool) -> Result<Outcome, String> {
        let on: Vec<Setting> = wants.iter().map(|w| w.on.clone()).collect();
        let mut todo = vec![];
        for (w, now) in wants.into_iter().zip(self.sys.read(&on)) {
            match now {
                Ok(None) if matches!(w.on, Setting::Piece(_)) => {} // this PC does not have it
                Ok(now) => todo.push((w, now)),
                Err(e) => return Err(format!("{}: {e}", w.on)), // nothing changed yet: without the old value there is no undo
            }
        }
        if todo.is_empty() {
            return Err("not on this PC".into());
        }
        if !self.sys.elevated() && todo.iter().any(|(w, _)| needs_admin(&w.on)) {
            return Err("administrator".into());
        }
        // on a copy: when it cannot be written, nothing changes in Windows and nothing may show as changed
        let before = {
            let mut live = self.journal();
            let mut j = live.clone();
            for (w, now) in &todo {
                let made = match &w.on {
                    Setting::Reg { key, .. } => self.made(key, &j)?,
                    Setting::Piece(_) => None,
                };
                let fresh = |made| Entry { on: w.on.clone(), prev: now.clone(), made, want: w.to.clone(), owners: vec![id.into()] };
                match j.at(&w.on) {
                    None => j.entries.push(fresh(made)),
                    // someone else changed it after DarkHub did: what is there now is what the user will want back
                    Some(e) if !now.as_ref().is_some_and(|n| meets(&w.on, &e.want, n)) => {
                        let made = made.or(e.made.take());
                        *e = fresh(made);
                    }
                    // for a while only: on top of what is there
                    Some(e) if e.want != w.to && id.starts_with(TEMPORARY) && !e.owners.iter().any(|o| o == id) => j.entries.push(fresh(None)),
                    // same setting, other value: the newer item takes over, the original stays
                    Some(e) if e.want != w.to => {
                        e.want = w.to.clone();
                        e.owners = vec![id.into()];
                    }
                    Some(e) if !e.owners.iter().any(|o| o == id) => e.owners.push(id.into()),
                    Some(_) => {}
                }
            }
            self.save(&j)?;
            std::mem::replace(&mut *live, j)
        };
        let mut out = Outcome::default();
        let mut wrote = vec![];
        for (w, now) in &todo {
            if now.as_ref().is_some_and(|n| meets(&w.on, &w.to, n)) {
                continue;
            }
            match self.sys.write(&w.on, Some(&w.to)) {
                Ok(()) => wrote.push(w),
                Err(e) => out.failed.push((w.on.to_string(), e)),
            }
            if !out.failed.is_empty() && !keep {
                break;
            }
        }
        let back: Vec<Setting> = wrote.iter().map(|w| w.on.clone()).collect();
        for (w, now) in wrote.iter().zip(self.sys.read(&back)) {
            match now {
                Ok(Some(n)) if meets(&w.on, &w.to, &n) => out.changed += 1,
                Ok(_) => out.failed.push((w.on.to_string(), "Windows did not keep the value".into())),
                Err(e) => out.failed.push((w.on.to_string(), e)),
            }
        }
        if !out.failed.is_empty() {
            if !keep || out.changed == 0 {
                let why = out.failed.iter().map(|(s, e)| format!("{s}: {e}")).collect::<Vec<_>>().join("; ");
                return Err(match self.take_back(before.entries, &todo) {
                    Ok(left) if left.is_empty() => why,
                    Ok(left) => format!("{why}. Not restored: {}", left.join(", ")),
                    Err(e) => format!("{why}. Not restored: {e}"),
                });
            }
            let mut j = self.journal();
            j.entries.retain(|e| !(e.owners == [id] && out.failed.iter().any(|f| f.0 == e.on.to_string())));
            self.save(&j)?;
        }
        Ok(out)
    }

    /// After a failure: every setting as it was found, also one that another item had set, and the records of before with it.
    /// Returns the settings that Windows did not give back; their new records stay, so that undoing can be tried again.
    fn take_back(&self, before: Vec<Entry>, todo: &[(Want, Option<Val>)]) -> Result<Vec<String>, String> {
        let mut j = self.journal();
        let new = std::mem::replace(&mut j.entries, before);
        let mut left = vec![];
        for (w, now) in todo.iter().rev() {
            let Some(e) = new.iter().rfind(|e| same(&e.on, &w.on)) else { continue };
            if let Err(why) = self.restore(&Entry { prev: now.clone(), ..e.clone() }) {
                j.entries.retain(|x| !same(&x.on, &w.on));
                j.entries.extend(new.iter().filter(|x| same(&x.on, &w.on)).cloned());
                left.push(format!("{}: {why}", w.on));
            } else if let (Setting::Reg { key, .. }, Some(made)) = (&e.on, &e.made) {
                // a key that is not empty stays
                left.extend(self.drop_keys(key, made).into_iter().map(|(k, why)| format!("{k}: {why}")));
            }
        }
        self.save(&j).map(|()| left)
    }

    /// The keys DarkHub created go away once nothing is left in them. Returns the ones Windows refused.
    fn drop_keys(&self, key: &str, made: &str) -> Vec<(String, String)> {
        let (mut k, mut failed) = (key, vec![]);
        while k.get(..made.len()).is_some_and(|p| p.eq_ignore_ascii_case(made)) {
            if let Err(e) = self.sys.drop_empty_key(k) {
                failed.push((k.into(), e));
            }
            let Some((up, _)) = k.rsplit_once('\\') else { break };
            k = up;
        }
        failed
    }

    /// Puts back exactly what was there before the item, except what another applied item still uses.
    pub fn undo(&self, id: &str) -> Result<Outcome, String> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        self.undo_now(id)
    }

    fn undo_now(&self, id: &str) -> Result<Outcome, String> {
        self.may_write()?;
        let mut j = self.journal();
        let mut out = Outcome::default();
        let mine: Vec<Entry> = j.owned(id).cloned().collect();
        if mine.is_empty() {
            return Err("nothing recorded".into());
        }
        if !self.sys.elevated() && mine.iter().any(|e| e.owners.len() == 1 && needs_admin(&e.on)) {
            return Err("administrator".into());
        }
        let mut keys = vec![];
        for e in mine.iter().rev() {
            let Some(at) = j.entries.iter().position(|x| x == e) else { continue };
            if e.owners.len() > 1 {
                j.entries[at].owners.retain(|o| o != id);
                continue;
            }
            // something temporary is on top: it will give back what this one would
            if let Some(over) = j.entries[at + 1..].iter_mut().find(|x| same(&x.on, &e.on)) {
                over.prev = e.prev.clone();
                over.made = e.made.clone();
                j.entries.remove(at);
                out.changed += 1;
                continue;
            }
            match self.restore(e) {
                Ok(()) => {
                    out.changed += 1;
                    j.entries.remove(at);
                    if let (Setting::Reg { key, .. }, Some(made)) = (&e.on, &e.made) {
                        keys.push((key.clone(), made.clone()));
                    }
                }
                Err(why) => out.failed.push((e.on.to_string(), why)),
            }
        }
        for (key, made) in keys {
            out.failed.extend(self.drop_keys(&key, &made));
        }
        self.save(&j)?;
        drop(j);
        if let Some(item) = self.cat.get(id) {
            out.later = self.live(item);
        }
        Ok(out)
    }

    fn restore(&self, e: &Entry) -> Result<(), String> {
        if !self.cat.may_touch(&e.on) {
            return Err("not a setting of the Optimizer".into());
        }
        // without this the way back would fail for ever, and the high performance plan would stay
        let balanced = Some(Val::Text("balanced".into()));
        let prev = match (&e.on, &e.prev) {
            (Setting::Piece(p), Some(Val::Text(plan))) if p == "power" && self.sys.plan_gone(plan) => &balanced,
            _ => &e.prev,
        };
        let back = || -> Result<bool, String> {
            Ok(match (prev, self.sys.read(std::slice::from_ref(&e.on)).remove(0)?) {
                (None, None) => true,
                (Some(a @ Val::Reg { .. }), Some(b)) => *a == b,
                (Some(a @ Val::Text(_)), Some(b)) => meets(&e.on, a, &b),
                // the thing itself is gone (adapter removed, service uninstalled): nothing left to put back
                (Some(Val::Text(_)), None) => true,
                _ => false,
            })
        };
        // already there: a setting that Windows refused to change also refuses to be written back
        if back()? {
            return Ok(());
        }
        // the service was uninstalled, or the card or its driver is another one: with the value would come back the shell of it
        if let Setting::Reg { key, .. } = &e.on && of_a_thing(key) && !self.sys.key_exists(key)? {
            return Ok(());
        }
        self.sys.write(&e.on, prev.as_ref())?;
        if back()? { Ok(()) } else { Err("Windows did not keep the previous value".into()) }
    }

    /// For what is on but was not switched on by DarkHub: the values of a standard Windows.
    pub fn reset(&self, id: &str) -> Result<Outcome, String> {
        self.may_write()?;
        let item = self.cat.get(id).ok_or("unknown item")?;
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let wants = self.cat.wants(item, &self.sys.facts(), &*self.sys);
        if self.journal().entries.iter().any(|e| wants.iter().any(|w| same(&w.on, &e.on))) {
            return Err("in use by another item".into());
        }
        if !self.sys.elevated() && wants.iter().any(|w| needs_admin(&w.on)) {
            return Err("administrator".into());
        }
        let on: Vec<Setting> = wants.iter().map(|w| w.on.clone()).collect();
        let (mut out, mut wrote) = (Outcome::default(), vec![]);
        for (w, now) in wants.iter().zip(self.sys.read(&on)) {
            let now = match now {
                Ok(Some(now)) => now,
                Ok(None) => continue,
                Err(e) => {
                    out.failed.push((w.on.to_string(), e));
                    continue;
                }
            };
            let Some(usual) = w.usual.as_ref().filter(|_| meets(&w.on, &w.to, &now)) else { continue };
            match self.sys.write(&w.on, usual.as_ref()) {
                Ok(()) => wrote.push((&w.on, usual)),
                Err(e) => out.failed.push((w.on.to_string(), e)),
            }
        }
        let back: Vec<Setting> = wrote.iter().map(|w| w.0.clone()).collect();
        for ((on, usual), now) in wrote.iter().zip(self.sys.read(&back)) {
            match (now, usual) {
                (Ok(None), None) => out.changed += 1,
                (Ok(Some(now)), Some(usual)) if meets(on, usual, &now) => out.changed += 1,
                (Ok(_), _) => out.failed.push((on.to_string(), "Windows did not keep the value".into())),
                (Err(e), _) => out.failed.push((on.to_string(), e)),
            }
        }
        for k in item.uses.iter().filter_map(|u| self.cat.get(u)).chain([item]).flat_map(|i| &i.reset_keys) {
            if let Err(e) = self.sys.delete_tree(k) {
                out.failed.push((k.clone(), e));
            }
        }
        out.later = self.live(item);
        Ok(out)
    }

    /// Topmost missing ancestor of `key` (itself included), or the one another entry already created above it.
    fn made(&self, key: &str, j: &Journal) -> Result<Option<String>, String> {
        let above = |m: &str| key.get(..m.len()).is_some_and(|p| p.eq_ignore_ascii_case(m)) && matches!(key.as_bytes().get(m.len()), None | Some(b'\\'));
        if let Some(m) = j.entries.iter().filter_map(|e| e.made.as_deref()).filter(|m| above(m)).min_by_key(|m| m.len()) {
            return Ok(Some(m.into()));
        }
        let (mut k, mut missing) = (key, None);
        while !self.sys.key_exists(k)? {
            missing = Some(k.to_string());
            let Some((up, _)) = k.rsplit_once('\\') else { break };
            k = up;
        }
        Ok(missing)
    }

    /// True when part of it only shows after signing in again.
    fn live(&self, item: &Item) -> bool {
        let parts = || item.uses.iter().filter_map(|u| self.cat.get(u)).chain([item]);
        let failed = parts().flat_map(|i| &i.live).filter(|l| self.sys.live(l).is_err()).count();
        failed > 0 || parts().any(|i| i.relogin)
    }

    /// Does the item show up only after Explorer restarts? The caller restarts it once per batch.
    pub fn wants_explorer(&self, id: &str) -> bool {
        self.cat.get(id).is_some_and(|i| i.explorer || i.uses.iter().any(|u| self.wants_explorer(u)))
    }
}

/// Start of the owner names of what is only set for a while.
pub const TEMPORARY: &str = "ultra:";

/// The engine of this PC, shared by both pages. The first call can wait and reads files: never from `show`.
pub fn engine() -> &'static Engine {
    static ENGINE: std::sync::LazyLock<Engine> = std::sync::LazyLock::new(|| {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = dh_core::settings::data_dir();
        let _ = std::fs::create_dir_all(&dir);
        // Two copies of the app would overwrite each other's journal. After an update the old one takes a moment to close.
        let lock = || std::fs::OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(dir.join("optimizer-journal.lock"));
        let held = (0..60).find_map(|_| lock().map_err(|_| std::thread::sleep(std::time::Duration::from_millis(250))).ok());
        let mut e = Engine::new(crate::catalog::catalog(), Box::new(crate::win::Win), dir.join("optimizer-journal.json"));
        e.other_open = held.is_none();
        std::mem::forget(held); // Windows closes it with the process
        if !e.other_open && let Ok(text) = std::fs::read_to_string(dh_core::settings::electron_dir().join("optimizer_undo_store.json")) {
            // a failure to save only means that it is read again next time
            let _ = e.import(|| crate::import::read(&text, e.cat, &e.sys.facts(), &*e.sys));
        }
        if !e.other_open && let Ok(text) = std::fs::read_to_string(dh_core::settings::electron_dir().join("latency-undo.json")) {
            let (saved, record) = crate::import::ultra(&text);
            let _ = e.import_ultra(saved, || crate::import::ultra_entries(&record, &*e.sys, crate::win::nic_named));
        }
        e
    });
    &ENGINE
}

/// Does the key come and go with a service, a driver or a device?
fn of_a_thing(key: &str) -> bool {
    use crate::catalog::{DISPLAY_CLASS, SERVICES};
    [SERVICES, DISPLAY_CLASS, r"HKLM\SYSTEM\CurrentControlSet\Enum"].iter().any(|p| key.get(..p.len()).is_some_and(|h| h.eq_ignore_ascii_case(p)) && key.as_bytes().get(p.len()) == Some(&b'\\'))
}

pub fn needs_admin(on: &Setting) -> bool {
    match on {
        Setting::Reg { key, .. } => !key.get(..5).is_some_and(|h| h.eq_ignore_ascii_case(r"HKCU\")),
        Setting::Piece(p) => !(p == "power" || p.starts_with("deny:")),
    }
}

fn judge(item: &Item, wants: &[Want], now: &HashMap<Setting, Read>, j: &Journal) -> Status {
    let ours = j.owned(&item.id).next().is_some();
    let mut s = Status { state: State::Absent, ours, by: None, usual: false };
    if item.action {
        s.state = State::Action;
        return s;
    }
    let entry = |w: &Want| j.entries.iter().rfind(|e| same(&e.on, &w.on));
    let (mut on, mut total, mut unread) = (0, 0, None);
    let mut held: Option<Vec<&String>> = None;
    for w in wants {
        // of many services, the ones Windows refused to change do not count once the item was applied
        if ours && !item.services.is_empty() && entry(w).is_none() {
            continue;
        }
        match now.get(&w.on) {
            None => unread = Some(String::new()),
            Some(Err(e)) => unread = Some(e.clone()),
            Some(Ok(None)) if matches!(w.on, Setting::Piece(_)) => continue,
            Some(Ok(v)) => on += usize::from(v.as_ref().is_some_and(|v| meets(&w.on, &w.to, v))),
        }
        total += 1;
        let who: Vec<&String> = entry(w).map_or(vec![], |e| e.owners.iter().filter(|o| **o != item.id).collect());
        held = Some(match held {
            None => who,
            Some(h) => h.into_iter().filter(|o| who.contains(o)).collect(),
        });
    }
    if total == 0 {
        return s;
    }
    s.usual = wants.iter().all(|w| w.usual.is_some() && entry(w).is_none());
    s.state = match unread {
        Some(e) => State::Unknown(e),
        None if on == total => State::On,
        // values that happen to match were not put there by this item
        None if on == 0 || !ours => State::Off,
        None => State::Partial(on, total),
    };
    if item.leftover && !ours && s.state == State::On {
        s.state = State::Absent; // nothing of it on this PC
        return s;
    }
    if !ours && s.state == State::On {
        s.by = held.and_then(|h| h.first().map(|o| (*o).clone()));
    }
    s
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::catalog::{DISPLAY_CLASS, catalog};
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;

    #[derive(Clone, Default, PartialEq, Debug)]
    pub struct World {
        pub keys: BTreeSet<String>,
        pub values: BTreeMap<(String, String), Val>,
        pub pieces: BTreeMap<String, String>,
    }

    /// A pretend Windows: registry and pieces in memory. `writes_left` makes it refuse writes from some point on.
    pub struct Fake {
        pub w: Mutex<World>,
        pub facts: Facts,
        pub writes_left: Mutex<usize>,
        pub admin: bool,
        pub accounts: Mutex<Option<[String; 2]>>,
    }

    impl Fake {
        pub fn new(build: u32) -> Arc<Self> {
            let facts = Facts {
                build,
                ram_kb: 16_000_000,
                gpus: ["nvidia", "amd", "intel"].iter().enumerate().map(|(i, v)| (format!(r"{DISPLAY_CLASS}\000{i}"), v.to_string())).collect(),
                nics: vec!["{11111111-2222-3333-4444-555555555555}".into()],
                plan: "381b4222-f694-41f0-9685-ff5bb260df2e".into(),
                cpu: "AMD Ryzen 7 5800X3D 8-Core Processor".into(),
                meltdown: true,
                battery: true,
                standby: true,
                silent: false,
                msi: vec![r"HKLM\SYSTEM\CurrentControlSet\Enum\PCI\VEN_10DE\3&1\Device Parameters\Interrupt Management\MessageSignaledInterruptProperties".into()],
            };
            Arc::new(Self { w: Mutex::default(), facts, writes_left: Mutex::new(usize::MAX), admin: true, accounts: Mutex::default() })
        }
        fn make(w: &mut World, key: &str) {
            let mut k = key.to_lowercase();
            // the hive itself always exists and is not listed
            while let Some((up, _)) = k.clone().rsplit_once('\\') {
                w.keys.insert(k);
                k = up.into();
            }
        }
        /// As the real one: `HKCU` is of the person at the desktop.
        fn key(&self, key: &str) -> String {
            crate::win::key_of(key, self.accounts.lock().unwrap().as_ref().map(|a| a[0].as_str())).to_lowercase()
        }
        pub fn put(&self, key: &str, name: &str, v: Val) {
            let key = self.key(key);
            let mut w = self.w.lock().unwrap();
            Self::make(&mut w, &key);
            w.values.insert((key, name.to_lowercase()), v);
        }
    }

    impl Sys for Arc<Fake> {
        fn plan_gone(&self, plan: &str) -> bool {
            self.w.lock().unwrap().pieces.get("deleted plan").is_some_and(|p| p == plan)
        }
        fn read(&self, on: &[Setting]) -> Vec<Read> {
            let w = self.w.lock().unwrap();
            on.iter().map(|s| Ok(match s {
                Setting::Reg { key, name } => w.values.get(&(self.key(key), name.to_lowercase())).cloned(),
                Setting::Piece(p) => w.pieces.get(p).map(|t| Val::Text(t.clone())),
            })).collect()
        }
        fn write(&self, on: &Setting, to: Option<&Val>) -> Result<(), String> {
            let mut left = self.writes_left.lock().unwrap();
            if *left == 0 {
                return Err("access denied".into());
            }
            *left -= 1;
            match (on, to) {
                (Setting::Reg { key, name }, None) => drop(self.w.lock().unwrap().values.remove(&(self.key(key), name.to_lowercase()))),
                (Setting::Reg { key, name }, Some(v)) => self.put(key, name, v.clone()),
                (Setting::Piece(p), Some(Val::Text(t))) => {
                    let t = match t.as_str() {
                        "high" => "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c",
                        "ultimate" => "e9a42b02-d5df-448d-aa00-03f14749eb61",
                        "balanced" => "381b4222-f694-41f0-9685-ff5bb260df2e",
                        t => t,
                    };
                    self.w.lock().unwrap().pieces.insert(p.clone(), t.into());
                }
                _ => unreachable!(),
            }
            Ok(())
        }
        fn key_exists(&self, key: &str) -> Result<bool, String> {
            Ok(!key.contains('\\') || self.w.lock().unwrap().keys.contains(&self.key(key)))
        }
        fn accounts(&self) -> Option<[String; 2]> {
            self.accounts.lock().unwrap().clone()
        }
        fn drop_empty_key(&self, key: &str) -> Result<(), String> {
            let mut w = self.w.lock().unwrap();
            let k = self.key(key);
            if !w.values.keys().any(|(x, _)| *x == k) && !w.keys.iter().any(|x| x.starts_with(&format!("{k}\\"))) {
                w.keys.remove(&k);
            }
            Ok(())
        }
        fn delete_tree(&self, key: &str) -> Result<(), String> {
            let k = self.key(key);
            let mut w = self.w.lock().unwrap();
            w.keys.retain(|x| *x != k && !x.starts_with(&format!("{k}\\")));
            w.values.retain(|(x, _), _| *x != k && !x.starts_with(&format!("{k}\\")));
            Ok(())
        }
        fn live(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn facts(&self) -> Facts {
            self.facts.clone()
        }
        fn elevated(&self) -> bool {
            self.admin
        }
    }

    pub struct Dir(PathBuf);
    impl Dir {
        pub fn new(n: &str) -> Self {
            Self(std::env::temp_dir().join(format!("dh-engine-{n}-{}", std::process::id())))
        }
        pub fn engine(&self, f: &Arc<Fake>) -> Engine {
            Engine::new(catalog(), Box::new(f.clone()), self.0.join("journal.json"))
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Puts every setting of the item in a state that is not what it asks for. 0: nothing exists; 1: other values, other type; 2: half already right.
    pub fn prepare(f: &Arc<Fake>, item: &Item, variant: usize) {
        for (s, _) in &item.services {
            f.put(&format!(r"HKLM\SYSTEM\CurrentControlSet\Services\{s}"), "Start", Val::Reg { kind: 4, data: vec![2, 0, 0, 0] });
        }
        for used in item.uses.iter().filter_map(|u| catalog().get(u)).chain([item]) {
            for r in used.rows.iter().filter(|_| used.dynamic == "existing") {
                Fake::make(&mut f.w.lock().unwrap(), &r.0);
            }
        }
        for (n, w) in catalog().wants(item, &f.facts, f).iter().enumerate() {
            match &w.on {
                Setting::Reg { name, .. } if name == "Start" && !item.services.is_empty() => {}
                Setting::Reg { key, name } => match variant {
                    0 => {}
                    1 if n % 2 == 0 => f.put(key, name, Val::Reg { kind: 3, data: vec![7, 7, 7] }),
                    1 => f.put(key, name, Val::Reg { kind: 1, data: b"\xe7\0\0\0".to_vec() }),
                    _ if n % 2 == 1 => f.put(key, name, w.to.clone()),
                    _ => {}
                },
                Setting::Piece(p) => {
                    let v = match p.split(':').next().unwrap() {
                        "service" => "2|1|run",
                        "power" => "a1841308-3541-4fab-bc81-f71556f20b4a",
                        "lastaccess" => ["", "2147483650", "2"][variant],
                        "bcd" if item.leftover => ["Yes", "No", "Yes"][variant],
                        "bcd" => ["", "No", ""][variant],
                        "capability" => "Installed",
                        "feature" | "reservedstorage" => "Enabled",
                        "tcp" => ["enabled", "enabled", "disabled"][variant],
                        "deny" | "denydir" => ["absent", "open", "absent"][variant],
                        "eee" | "nic" => "1",
                        "cpu" => "5",
                        "hibernate" => ["", "1", ""][variant],
                        "task" => "on",
                        other => panic!("{other}"),
                    };
                    f.w.lock().unwrap().pieces.insert(p.clone(), v.into());
                }
            }
        }
    }

    /// The proof: every item of the catalogue, from three starting points, applies, reads as active and goes back to exactly what was there.
    #[test]
    fn every_item_applies_and_undoes_exactly() {
        let dir = Dir::new("all");
        let mut done = BTreeSet::new();
        for (variant, build) in (0..3).flat_map(|v| [(v, 19045), (v, 26100)]) {
            for item in catalog().items.iter().filter(|i| !i.action) {
                let f = Fake::new(build);
                prepare(&f, item, variant);
                if catalog().wants(item, &f.facts, &f).is_empty() {
                    continue; // made for the other Windows version
                }
                let before = f.w.lock().unwrap().clone();
                let e = dir.engine(&f);
                let wrong = e.status_of(&item.id).unwrap().state;
                assert!(matches!(wrong, State::Off | State::Partial(..) | State::On), "{} {wrong:?}", item.id);
                e.apply(&item.id).unwrap_or_else(|x| panic!("{}: {x}", item.id));
                let s = e.status_of(&item.id).unwrap();
                assert!(s.state == State::On && s.ours, "{}: {s:?}", item.id);
                drop(e);
                // the app closed: another process undoes it from the file
                let e = dir.engine(&f);
                assert_eq!(e.applied(), [item.id.clone()]);
                let o = e.undo(&item.id).unwrap();
                assert!(o.failed.is_empty(), "{}: {o:?}", item.id);
                assert_eq!(*f.w.lock().unwrap(), before, "{} (start {variant}, build {build})", item.id);
                assert!(e.applied().is_empty());
                done.insert(&item.id);
            }
        }
        let missed: Vec<_> = catalog().items.iter().filter(|i| !i.action && !done.contains(&i.id)).map(|i| &i.id).collect();
        assert!(missed.is_empty(), "{missed:?}");
    }

    /// Hundreds of days of somebody who tries everything: tweaks and ready profiles over each other, Ultra Low Latency on top,
    /// some undone in the middle, DarkHub closed and opened. Undone in any order, Windows is as on the first day.
    #[test]
    fn any_mix_undone_in_any_order_goes_back() {
        let dir = Dir::new("mix");
        let ids: Vec<&str> = catalog().items.iter().filter(|i| !i.action).map(|i| i.id.as_str()).collect();
        for seed in 0..120u64 {
            let mut x = seed * 7919 + 1;
            let mut dice = |n: usize| {
                x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                (x >> 33) as usize % n
            };
            let f = Fake::new([19045, 22631, 26100, 26300][dice(4)]);
            for i in catalog().items.iter().filter(|i| !i.action) {
                prepare(&f, i, dice(3));
            }
            let before = f.w.lock().unwrap().clone();
            let mut e = dir.engine(&f);
            let mut did = vec![];
            for _ in 0..30 {
                let on = e.applied();
                match dice(10) {
                    0..=4 => {
                        let id = ids[dice(ids.len())];
                        did.push(format!("+{id}"));
                        let r = e.apply(id);
                        assert!(r.is_ok() || r == Err("not on this PC".into()), "{seed} {did:?} {r:?}");
                    }
                    5 => {
                        let p = &catalog().profiles[dice(catalog().profiles.len())];
                        did.push(format!("+{}", p.id));
                        for id in p.items.iter().filter(|i| !catalog().get(i).unwrap().action) {
                            let _ = e.apply(id);
                        }
                    }
                    6 => {
                        did.push("+ultra".into());
                        let text = |p: &str, to: &str| Want { on: Setting::Piece(p.into()), to: Val::Text(to.into()), usual: None };
                        let _ = e.apply_as("ultra:powerPlanHigh", vec![text("power", "high")]);
                        let zero = |n: &str| Want { on: Setting::Reg { key: crate::win::MOUSE.into(), name: n.into() }, to: crate::latency::sz("0"), usual: None };
                        let _ = e.apply_as("ultra:disableMouseAcceleration", vec![zero("MouseSpeed"), zero("MouseThreshold1"), zero("MouseThreshold2")]);
                    }
                    7 | 8 if !on.is_empty() => {
                        let id = &on[dice(on.len())];
                        did.push(format!("-{id}"));
                        assert_eq!(e.undo(id).unwrap().failed, [], "{seed} {did:?}");
                    }
                    _ => {
                        drop(e);
                        e = dir.engine(&f);
                    }
                }
            }
            loop {
                let on = e.applied();
                if on.is_empty() {
                    break;
                }
                let id = &on[dice(on.len())];
                did.push(format!("-{id}"));
                assert_eq!(e.undo(id).unwrap().failed, [], "{seed} {did:?}");
            }
            let after = f.w.lock().unwrap().clone();
            let odd: Vec<_> = before.values.iter().filter(|v| after.values.get(v.0) != Some(v.1)).map(|v| v.0).chain(after.values.keys().filter(|k| !before.values.contains_key(*k))).collect();
            assert!(after == before, "{seed}: {odd:?} after {did:?}");
        }
    }

    /// The service was uninstalled or the card taken out since then: undoing does not bring back a key that is only a shell.
    #[test]
    fn what_is_gone_leaves_no_shell_behind() {
        let dir = Dir::new("gone");
        let f = Fake::new(26100);
        prepare(&f, catalog().get("tweak:servicesManual").unwrap(), 1);
        prepare(&f, catalog().get("optimizer:msiMode").unwrap(), 1);
        let e = dir.engine(&f);
        for id in ["tweak:servicesManual", "optimizer:msiMode"] {
            let key = e.apply(id).map(|_| e.records(id).into_iter().find_map(|r| match r { (Setting::Reg { key, .. }, Some(_), _) => Some(key), _ => None })).unwrap().unwrap();
            f.delete_tree(&key).unwrap();
            assert_eq!(e.undo(id).unwrap().failed, []);
            assert_eq!(f.key_exists(&key), Ok(false), "{key}");
        }
        assert!(e.applied().is_empty());
        // a key of the tweak itself is made again: what was in it is what the person had
        let key = r"HKCU\Control Panel\Mouse";
        f.put(key, "MouseSpeed", crate::latency::sz("1"));
        e.apply("optimizer:disableMouseAcceleration").unwrap();
        f.delete_tree(key).unwrap();
        assert_eq!(e.undo("optimizer:disableMouseAcceleration").unwrap().failed, []);
        assert_eq!(f.read(&[Setting::Reg { key: key.into(), name: "MouseSpeed".into() }]), [Ok(Some(crate::latency::sz("1")))]);
    }

    /// DarkHub opened with the password of another account changes the person at the desktop, the record says whose it is, and
    /// neither account undoes the other.
    #[test]
    fn each_account_keeps_its_own() {
        let dir = Dir::new("who");
        let f = Fake::new(26100);
        let (id, store) = ("tweak:taskbarAlignLeft", "tweak:disableStoreSearchResults");
        prepare(&f, catalog().get(store).unwrap(), 1);
        f.put(r"HKU\S-1-5-21-2\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced", "TaskbarAl", Val::Reg { kind: 4, data: vec![1, 0, 0, 0] });
        let first = f.w.lock().unwrap().clone();
        let at = |who: Option<&str>| {
            *f.accounts.lock().unwrap() = who.map(|w| [w.into(), "S-1-5-21-1".into()]);
            dir.engine(&f)
        };
        let theirs = |name: &str| f.w.lock().unwrap().values.keys().filter(|k| k.0.starts_with(name)).count();
        let e = at(Some("S-1-5-21-2"));
        for id in [id, store, "tweak:longPaths"] {
            e.apply(id).unwrap();
        }
        assert_eq!((theirs("hkcu"), e.status_of(id).unwrap().state), (0, State::On));
        let file = std::fs::read_to_string(dir.0.join("journal.json")).unwrap();
        assert!(file.contains("HKU\\\\S-1-5-21-2\\\\") && file.contains("deny:S-1-5-21-2") && !file.contains("HKCU") && !file.contains("LOCALAPPDATA"), "{file}");
        // the owner of the password signs in: only what is of the whole PC shows, and their own choice is another one
        let e = at(None);
        assert_eq!(e.applied(), ["tweak:longPaths"]);
        assert_eq!(e.status_of(id).map(|s| (s.state, s.ours)), Some((State::Off, false)));
        assert!(e.undo(id).is_err());
        e.apply(id).unwrap();
        assert!(theirs("hkcu") > 0);
        // back at the desk of the person, and of a third one
        assert_eq!(at(Some("S-1-5-21-3")).applied(), ["tweak:longPaths"]);
        let e = at(Some("S-1-5-21-2"));
        assert_eq!(e.applied(), ["tweak:longPaths", store, id]);
        for id in [store, id] {
            assert_eq!(e.undo(id).unwrap().failed, []);
        }
        assert!(theirs("hkcu") > 0);
        let e = at(None);
        for id in ["tweak:longPaths", id] {
            assert_eq!(e.undo(id).unwrap().failed, []);
        }
        assert_eq!(*f.w.lock().unwrap(), first);
    }

    /// What the Electron edition left is of the account DarkHub runs as, never of another person at the desktop.
    #[test]
    fn an_old_edition_does_not_speak_for_another_person() {
        let (dir, f, id) = (Dir::new("who-old"), Fake::new(26100), "tweak:taskbarAlignLeft");
        let want = catalog().wants(catalog().get(id).unwrap(), &f.facts, &f).remove(0);
        let old = |owner: &str| vec![Entry { on: want.on.clone(), prev: None, made: None, want: want.to.clone(), owners: vec![owner.into()] }];
        *f.accounts.lock().unwrap() = Some(["S-1-5-21-2".into(), "S-1-5-21-1".into()]);
        let e = dir.engine(&f);
        assert_eq!((e.import(|| old(id)), e.import_ultra(5, || old("ultra:x"))), (Ok(1), Ok(0)));
        assert_eq!(e.applied(), Vec::<String>::new());
        *f.accounts.lock().unwrap() = None;
        assert_eq!(dir.engine(&f).applied(), [id]);
    }

    /// Windows refuses a write in the middle, or DarkHub dies there: nothing stays half done.
    #[test]
    fn a_failure_or_a_crash_in_the_middle_goes_back() {
        let dir = Dir::new("fail");
        for id in ["optimizer:kernelExtreme", "optimizer:advancedNetwork", "tweak:blockAdsAndSuggestions"] {
            for n in 0..6 {
                let f = Fake::new(26100);
                prepare(&f, catalog().get(id).unwrap(), 1);
                let before = f.w.lock().unwrap().clone();
                *f.writes_left.lock().unwrap() = n;
                let e = dir.engine(&f);
                let _ = e.apply(id);
                // now as after a crash: a new process with the journal of the old one
                *f.writes_left.lock().unwrap() = usize::MAX;
                let e = dir.engine(&f);
                for id in e.applied() {
                    assert!(e.undo(&id).unwrap().failed.is_empty());
                }
                assert_eq!(*f.w.lock().unwrap(), before, "{id} after {n} writes");
            }
        }
    }
    /// The pretend Windows, and somebody who sees every write before it happens and can refuse it.
    struct Watched<F>(Arc<Fake>, F);
    impl<F: Fn(&Setting, Option<&Val>) -> Result<(), String> + Send + Sync> Sys for Watched<F> {
        fn read(&self, on: &[Setting]) -> Vec<Read> { self.0.read(on) }
        fn write(&self, on: &Setting, to: Option<&Val>) -> Result<(), String> { self.1(on, to).and_then(|()| self.0.write(on, to)) }
        fn key_exists(&self, k: &str) -> Result<bool, String> { self.0.key_exists(k) }
        fn drop_empty_key(&self, k: &str) -> Result<(), String> { self.0.drop_empty_key(k) }
        fn delete_tree(&self, k: &str) -> Result<(), String> { self.0.delete_tree(k) }
        fn live(&self, _: &str) -> Result<(), String> { Ok(()) }
        fn facts(&self) -> Facts { self.0.facts() }
        fn elevated(&self) -> bool { true }
    }

    #[test]
    fn a_failure_reports_and_restores_at_once() {
        // the first write works, the second is refused, undoing is allowed again
        let n = Mutex::new(0);
        let dir = Dir::new("once");
        let f = Fake::new(26100);
        let before = f.w.lock().unwrap().clone();
        let once = Watched(f.clone(), move |_: &Setting, _: Option<&Val>| {
            let mut n = n.lock().unwrap();
            *n += 1;
            if *n == 2 { Err("refused".into()) } else { Ok(()) }
        });
        let e = Engine::new(catalog(), Box::new(once), dir.0.join("journal.json"));
        let why = e.apply("group:kernelCore").unwrap_err();
        assert!(why.contains("refused") && !why.contains("Not restored"), "{why}");
        assert_eq!(*f.w.lock().unwrap(), before);
        assert!(e.applied().is_empty());
    }

    /// Every item: before a value changes, what is there now is already in the journal on the disk, and it stays there until it is back.
    #[test]
    fn the_old_value_is_on_disk_before_anything_changes() {
        let (mut items, seen) = (0, Arc::new(Mutex::new(0)));
        for item in catalog().items.iter().filter(|i| !i.action) {
            let dir = Dir::new("order");
            let f = Fake::new(26100);
            prepare(&f, item, 1);
            if catalog().wants(item, &f.facts, &f).is_empty() {
                continue;
            }
            let (file, world, count) = (dir.0.join("journal.json"), f.clone(), seen.clone());
            let strict = Watched(f.clone(), move |on: &Setting, to: Option<&Val>| {
                let j: Journal = serde_json::from_slice(&std::fs::read(&file).expect("a journal")).unwrap();
                let e = j.entries.iter().find(|e| same(&e.on, on)).unwrap_or_else(|| panic!("{on} changes without a record"));
                let now = world.read(std::slice::from_ref(on)).remove(0).unwrap();
                assert!(e.prev == now || e.prev.as_ref() == to, "{on}: {:?} is recorded, {now:?} is there", e.prev);
                *count.lock().unwrap() += 1;
                Ok(())
            });
            let e = Engine::new(catalog(), Box::new(strict), dir.0.join("journal.json"));
            e.apply(&item.id).unwrap_or_else(|x| panic!("{}: {x}", item.id));
            assert!(e.undo(&item.id).unwrap().failed.is_empty(), "{}", item.id);
            items += 1;
        }
        assert!(items > 100 && *seen.lock().unwrap() > 2 * items, "{items} items, {} writes", seen.lock().unwrap());
    }

    /// Tweaks that set the same thing are read again together.
    #[test]
    fn neighbours_share_a_setting() {
        let dir = Dir::new("near");
        let f = Fake::new(26100);
        let e = dir.engine(&f);
        let near = |id: &str| e.near(&[id], &f.facts).iter().map(|i| i.id.as_str()).collect::<Vec<_>>();
        assert!(near("optimizer:taskbarTweaks").contains(&"tweak:taskbarEndTask") && near("tweak:taskbarEndTask").contains(&"optimizer:taskbarTweaks"));
        assert!(near("tweak:preferIPv4").contains(&"tweak:disableIPv6") && near("group:hags").contains(&"group:hags-off"));
        assert_eq!(near("tweak:longPaths"), ["tweak:longPaths"]);
        assert!(near("optimizer:flushDns").is_empty());
    }

    #[test]
    fn shared_pieces_stay_while_another_item_needs_them() {
        let dir = Dir::new("shared");
        let f = Fake::new(26100);
        prepare(&f, catalog().get("optimizer:kernelExtreme").unwrap(), 1);
        let before = f.w.lock().unwrap().clone();
        let e = dir.engine(&f);
        e.apply("optimizer:kernelExtreme").unwrap();
        assert_eq!(e.status_of("optimizer:optimizeGameRoute").unwrap().by.as_deref(), Some("optimizer:kernelExtreme"));
        assert!(e.reset("optimizer:optimizeGameRoute").is_err(), "would break the other item");
        e.apply("optimizer:optimizeGameRoute").unwrap();
        e.undo("optimizer:kernelExtreme").unwrap();
        assert_eq!(e.status_of("optimizer:optimizeGameRoute").unwrap().state, State::On);
        assert_eq!(e.status_of("optimizer:timerTuning").unwrap().state, State::Off);
        e.undo("optimizer:optimizeGameRoute").unwrap();
        assert_eq!(*f.w.lock().unwrap(), before);
    }

    /// One plan after the other: the first plan is what comes back, whichever is undone.
    #[test]
    fn the_newer_power_plan_takes_over_and_the_original_comes_back() {
        let dir = Dir::new("plan");
        let f = Fake::new(26100);
        f.w.lock().unwrap().pieces.insert("power".into(), "a1841308-3541-4fab-bc81-f71556f20b4a".into());
        let e = dir.engine(&f);
        e.apply("optimizer:powerPlanHighPerformance").unwrap();
        e.apply("optimizer:powerPlanUltimate").unwrap();
        assert_eq!(e.applied(), ["optimizer:powerPlanUltimate"]);
        e.undo("optimizer:powerPlanUltimate").unwrap();
        assert_eq!(f.w.lock().unwrap().pieces["power"], "a1841308-3541-4fab-bc81-f71556f20b4a");
    }

    /// The new choice fails: the one that was on stays on, with its record.
    #[test]
    fn a_failure_keeps_what_another_item_had_set() {
        let dir = Dir::new("takeover");
        let f = Fake::new(26100);
        let (mine, high) = ("a1841308-3541-4fab-bc81-f71556f20b4a", "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c");
        let power = || f.w.lock().unwrap().pieces["power"].clone();
        f.w.lock().unwrap().pieces.insert("power".into(), mine.into());
        let no = Watched(f.clone(), |_: &Setting, to: Option<&Val>| if to == Some(&Val::Text("ultimate".into())) { Err("refused".into()) } else { Ok(()) });
        let e = Engine::new(catalog(), Box::new(no), dir.0.join("journal.json"));
        e.apply("optimizer:powerPlanHighPerformance").unwrap();
        let why = e.apply("optimizer:powerPlanUltimate").unwrap_err();
        assert!(why.contains("refused") && !why.contains("Not restored"), "{why}");
        assert_eq!((power().as_str(), e.applied()), (high, vec!["optimizer:powerPlanHighPerformance".to_string()]));
        // the file says the same
        dir.engine(&f).undo("optimizer:powerPlanHighPerformance").unwrap();
        assert_eq!(power(), mine);
    }

    /// Two tweaks that exclude each other: when the new one is refused, the one that gave way is on again.
    #[test]
    fn a_failure_gives_the_excluded_one_back() {
        let dir = Dir::new("excluded");
        let f = Fake::new(26100);
        let (old, new) = ("tweak:disableMpo", "tweak:overlayMinFps");
        assert!(catalog().get(new).unwrap().conflicts.iter().any(|c| c == old));
        let no = Watched(f.clone(), |on: &Setting, to: Option<&Val>| if to.is_some() && on.to_string().contains("OverlayMinFPS") { Err("refused".into()) } else { Ok(()) });
        let before = f.w.lock().unwrap().clone();
        let e = Engine::new(catalog(), Box::new(no), dir.0.join("journal.json"));
        e.apply(old).unwrap();
        let on = f.w.lock().unwrap().clone();
        assert!(e.apply(new).unwrap_err().contains("refused"));
        assert_eq!((e.applied(), &*f.w.lock().unwrap()), (vec![old.to_string()], &on));
        e.undo(old).unwrap();
        assert_eq!(*f.w.lock().unwrap(), before);
    }

    /// Only the shortcut of Sticky, Toggle and Filter Keys is taken away: who uses them keeps them on.
    #[test]
    fn who_uses_sticky_keys_keeps_them() {
        let dir = Dir::new("sticky");
        let key = r"HKCU\Control Panel\Accessibility\";
        let text = |s: &str| Val::Reg { kind: 1, data: format!("{s}\0").encode_utf16().flat_map(u16::to_le_bytes).collect() };
        for (id, part, now, then) in [("tweak:disableStickyKeys", "StickyKeys", "511", "507"), ("tweak:disableStickyKeys", "StickyKeys", "510", "506"), ("tweak:disableAccessibilityHotkeys", "Keyboard Response", "127", "123"), ("tweak:disableAccessibilityHotkeys", "ToggleKeys", "63", "59")] {
            let f = Fake::new(26100);
            f.put(&format!("{key}{part}"), "Flags", text(now));
            let flags = || f.w.lock().unwrap().values.iter().find(|(k, _)| k.0.ends_with(&part.to_lowercase())).unwrap().1.clone();
            let e = dir.engine(&f);
            assert_eq!(e.status_of(id).unwrap().state, State::Off, "{part} {now}");
            e.apply(id).unwrap();
            assert_eq!((flags(), e.status_of(id).unwrap().state), (text(then), State::On));
            e.undo(id).unwrap();
            assert_eq!(flags(), text(now));
        }
        // off already, not by DarkHub: the way back turns on the shortcut and nothing else
        let f = Fake::new(26100);
        f.put(&format!("{key}StickyKeys"), "Flags", text("507"));
        let e = dir.engine(&f);
        assert_eq!(e.status_of("tweak:disableStickyKeys").unwrap(), Status { state: State::On, ours: false, by: None, usual: true });
        e.reset("tweak:disableStickyKeys").unwrap();
        assert_eq!(*f.w.lock().unwrap().values.values().next().unwrap(), text("511"));
    }

    /// What 1.2.0 set and this version does not any more is still given back by the record it left.
    #[test]
    fn records_of_dropped_settings_are_undone() {
        let f = Fake::new(26100);
        let word = |v: u32| Val::Reg { kind: 4, data: v.to_le_bytes().into() };
        let old = [("optimizer:darkModeAndColors", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "EnableTransparency"), ("optimizer:blockAdsAndSuggestions", r"HKCU\Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager", "RotatingLockScreenEnabled"), ("optimizer:advancedNetwork", r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Psched", "NonBestEffortLimit")];
        for (n, (id, key, name)) in old.into_iter().enumerate() {
            let dir = Dir::new(&format!("retired{n}"));
            assert!(!catalog().wants(catalog().get(id).unwrap(), &f.facts, &f).iter().any(|w| w.on.to_string().contains(name)), "{id} still sets {name}");
            f.put(key, name, word(1));
            let on = Setting::Reg { key: key.into(), name: name.into() };
            let e = dir.engine(&f);
            assert_eq!(e.import(|| vec![Entry { on: on.clone(), prev: Some(word(7)), made: None, want: word(1), owners: vec![id.into()] }]), Ok(1));
            assert!(e.undo(id).unwrap().failed.is_empty());
            assert_eq!(f.read(&[on]), [Ok(Some(word(7)))]);
        }
    }

    /// Turned on by an older DarkHub, with one setting less than today: turning it on again adds it, and the way back is still the first one.
    #[test]
    fn a_tweak_that_grew_is_completed_and_undone() {
        let (dir, f, id) = (Dir::new("grew"), Fake::new(26100), "tweak:fasterMenus");
        let menus = &catalog().wants(catalog().get(id).unwrap(), &f.facts, &f)[0];
        let Setting::Reg { key, name } = &menus.on else { panic!() };
        let mine = crate::latency::sz("250");
        f.put(key, name, menus.to.clone());
        let e = dir.engine(&f);
        e.import(|| vec![Entry { on: menus.on.clone(), prev: Some(mine.clone()), made: None, want: menus.to.clone(), owners: vec![id.into()] }]).unwrap();
        assert!(matches!(e.status_of(id).unwrap().state, State::Partial(1, 3)));
        e.apply(id).unwrap();
        assert_eq!(e.status_of(id).unwrap().state, State::On);
        assert!(e.undo(id).unwrap().failed.is_empty() && e.applied().is_empty());
        assert_eq!(f.read(std::slice::from_ref(&menus.on)), [Ok(Some(mine))]);
        assert_eq!(e.status_of(id).unwrap().state, State::Off);
    }

    /// The record cannot be written: Windows is not touched, and nothing shows as changed or loses its way back.
    #[test]
    fn without_a_record_nothing_changes() {
        let dir = Dir::new("norecord");
        let f = Fake::new(26100);
        f.w.lock().unwrap().pieces.insert("power".into(), "a1841308-3541-4fab-bc81-f71556f20b4a".into());
        dir.engine(&f).apply("optimizer:powerPlanHighPerformance").unwrap();
        let mut e = dir.engine(&f);
        e.other_open = true;
        let (before, held) = (f.w.lock().unwrap().clone(), e.records("optimizer:powerPlanHighPerformance"));
        assert!(e.apply("optimizer:powerPlanUltimate").is_err() && e.apply("tweak:showFileExtensions").is_err() && e.reset("optimizer:classicContextMenu").is_err());
        assert_eq!(*f.w.lock().unwrap(), before);
        assert_eq!((e.applied(), e.records("optimizer:powerPlanHighPerformance")), (vec!["optimizer:powerPlanHighPerformance".to_string()], held));
        assert!(!e.status_of("tweak:showFileExtensions").unwrap().ours);
    }

    #[test]
    fn ultra_goes_on_top_and_gives_back_what_the_optimizer_set() {
        let dir = Dir::new("top");
        let f = Fake::new(26100);
        let power = || f.w.lock().unwrap().pieces["power"].clone();
        let (mine, high, balanced) = ("a1841308-3541-4fab-bc81-f71556f20b4a", "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c", "381b4222-f694-41f0-9685-ff5bb260df2e");
        let ultra = || vec![Want { on: Setting::Piece("power".into()), to: Val::Text("high".into()), usual: None }];
        f.w.lock().unwrap().pieces.insert("power".into(), mine.into());
        let e = dir.engine(&f);
        e.apply("optimizer:powerPlanBalanced").unwrap();
        e.apply_as("ultra:power", ultra()).unwrap();
        assert_eq!(power(), high);
        e.undo("ultra:power").unwrap();
        assert_eq!(power(), balanced);
        // the one below goes first
        e.apply_as("ultra:power", ultra()).unwrap();
        e.undo("optimizer:powerPlanBalanced").unwrap();
        assert_eq!(power(), high);
        e.undo("ultra:power").unwrap();
        assert_eq!(power(), mine);
        assert!(e.applied().is_empty() && e.apply_as("x", vec![Want { on: Setting::Piece("service:EventLog".into()), to: Val::Text("4|0|stop".into()), usual: None }]).is_err());
    }

    #[test]
    fn conflicts_are_undone_first_and_admin_is_needed() {
        let dir = Dir::new("conflict");
        let f = Fake::new(26100);
        let e = dir.engine(&f);
        e.apply("tweak:preferIPv4").unwrap();
        e.apply("tweak:disableIPv6").unwrap();
        assert_eq!(e.applied(), ["tweak:disableIPv6"]);
        e.undo("tweak:disableIPv6").unwrap();
        assert_eq!(*f.w.lock().unwrap(), World::default());

        let mut user = Fake::new(26100);
        Arc::get_mut(&mut user).unwrap().admin = false;
        let e = Dir::new("user").engine(&user);
        assert_eq!(e.apply("tweak:preferIPv4").unwrap_err(), "administrator");
        assert_eq!(*user.w.lock().unwrap(), World::default());
        let mine = Dir::new("user");
        let e = mine.engine(&user);
        e.apply("tweak:showFileExtensions").unwrap();
        e.undo("tweak:showFileExtensions").unwrap();
    }

    #[test]
    fn resets_what_was_on_before_darkhub() {
        let dir = Dir::new("reset");
        let f = Fake::new(26100);
        let item = catalog().get("optimizer:classicContextMenu").unwrap();
        for w in catalog().wants(item, &f.facts, &f) {
            if let Setting::Reg { key, name } = &w.on {
                f.put(key, name, w.to.clone());
            }
        }
        let e = dir.engine(&f);
        let s = e.status_of(&item.id).unwrap();
        assert!(s.state == State::On && !s.ours && s.usual);
        e.reset(&item.id).unwrap();
        assert_eq!(e.status_of(&item.id).unwrap().state, State::Off);
        assert!(!f.w.lock().unwrap().keys.iter().any(|k| k.contains("86ca1aa0")));
    }

    /// Windows says yes and keeps the old value: that is not "done".
    #[test]
    fn a_reset_that_did_not_hold_is_told() {
        struct Deaf(Arc<Fake>);
        impl Sys for Deaf {
            fn read(&self, on: &[Setting]) -> Vec<Read> { self.0.read(on) }
            fn write(&self, _: &Setting, _: Option<&Val>) -> Result<(), String> { Ok(()) }
            fn key_exists(&self, k: &str) -> Result<bool, String> { self.0.key_exists(k) }
            fn drop_empty_key(&self, _: &str) -> Result<(), String> { Ok(()) }
            fn delete_tree(&self, _: &str) -> Result<(), String> { Ok(()) }
            fn live(&self, _: &str) -> Result<(), String> { Ok(()) }
            fn facts(&self) -> Facts { self.0.facts() }
            fn elevated(&self) -> bool { true }
        }
        let (dir, f) = (Dir::new("deaf"), Fake::new(26100));
        let w = &catalog().wants(catalog().get("tweak:longPaths").unwrap(), &f.facts, &f)[0];
        let Setting::Reg { key, name } = &w.on else { panic!() };
        f.put(key, name, w.to.clone());
        let o = Engine::new(catalog(), Box::new(Deaf(f)), dir.0.join("journal.json")).reset("tweak:longPaths").unwrap();
        assert_eq!((o.changed, o.failed.len()), (0, 1), "{o:?}");
    }

    /// The plan of before was deleted while ours was on (the one of Fine tuning, for example): Balanced comes, and nothing stays pending.
    #[test]
    fn a_deleted_plan_gives_way_to_balanced() {
        let (dir, f) = (Dir::new("no-plan"), Fake::new(26100));
        let old = "44415248-5542-4c41-4e00-000000000001";
        f.w.lock().unwrap().pieces.insert("power".into(), old.into());
        let e = dir.engine(&f);
        e.apply("optimizer:powerPlanHighPerformance").unwrap();
        f.w.lock().unwrap().pieces.insert("deleted plan".into(), old.into());
        let o = e.undo("optimizer:powerPlanHighPerformance").unwrap();
        assert!(o.failed.is_empty() && e.applied().is_empty(), "{o:?}");
        assert_eq!(f.w.lock().unwrap().pieces["power"], "381b4222-f694-41f0-9685-ff5bb260df2e");
    }

    /// A clock forced by hand: offered only while it is there, taken out whole, and put back as it was.
    #[test]
    fn a_leftover_is_only_offered_where_it_is() {
        let (dir, f) = (Dir::new("leftover"), Fake::new(26100));
        let id = "tweak:forcedClock";
        let put = |v: [&str; 3]| f.w.lock().unwrap().pieces.extend(["useplatformclock", "useplatformtick", "tscsyncpolicy"].iter().zip(v).map(|(n, v)| (format!("bcd:{n}"), v.to_string())));
        put(["", "", ""]);
        let e = dir.engine(&f);
        assert_eq!(e.status_of(id).unwrap().state, State::Absent);
        put(["Yes", "", "Enhanced"]);
        assert_eq!(e.status_of(id).unwrap().state, State::Off);
        e.apply(id).unwrap();
        assert_eq!(e.status_of(id).unwrap().state, State::On, "DarkHub did it: the way back stays in sight");
        e.undo(id).unwrap();
        assert_eq!(f.w.lock().unwrap().pieces["bcd:tscsyncpolicy"], "Enhanced");
    }

    #[test]
    fn a_broken_journal_is_kept_aside() {
        // there, but not readable: it is left alone, and nothing changes without it
        let (locked, f) = (Dir::new("unread"), Fake::new(26100));
        std::fs::create_dir_all(locked.0.join("journal.json")).unwrap();
        let e = locked.engine(&f);
        assert!(e.unread && !e.broken && e.apply("tweak:showFileExtensions").is_err() && e.reset("tweak:showFileExtensions").is_err());
        assert_eq!(*f.w.lock().unwrap(), World::default());
        assert!(e.applied().is_empty());
        let dir = Dir::new("broken");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("journal.json"), "{oops").unwrap();
        assert!(dir.engine(&Fake::new(1)).broken && dir.0.join("journal.broken").is_file());
    }

    /// The same engine on the real registry, in a private key that the test deletes.
    #[test]
    fn real_registry_round_trip() {
        use sysops_core::{reg, values::split_key};
        let root = format!(r"HKCU\Software\DarkHubNativeTest{}", std::process::id());
        struct Clean(String);
        impl Drop for Clean {
            fn drop(&mut self) {
                let _ = reg::delete_key(&split_key(&self.0).unwrap());
            }
        }
        let _clean = Clean(root.clone());
        let rows = [("a", "REG_DWORD", "1"), ("b", "REG_SZ", "x"), ("c", "REG_BINARY", "0102"), ("", "REG_SZ", "")]
            .map(|(n, t, v)| serde_json::json!([format!(r"{root}\one"), n, t, v, null])).into_iter()
            .chain([serde_json::json!([format!(r"{root}\new\deep\er"), "d", "REG_DWORD", "5", null])]).collect::<Vec<_>>();
        let cat: &'static Catalog = Box::leak(Box::new(Catalog::parse(&serde_json::json!({"items": [{"id": "t", "category": "x", "rows": rows}]}).to_string()).unwrap()));
        let p = |k: &str| split_key(&format!(r"{root}\{k}")).unwrap();
        // odd starting point: a number stored as raw bytes with another type, one value missing, one key missing
        reg::set_raw(&p("one"), "a", 11, &[1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
        reg::set_raw(&p("one"), "b", 2, "%SystemRoot%\0".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>().as_slice()).unwrap();
        let look = || (["a", "b", "c", ""].map(|n| reg::get_raw(&p("one"), n).unwrap()), reg::subkeys(&split_key(&root).unwrap()).unwrap());
        let before = look();
        let dir = Dir::new("real");
        let e = Engine::new(cat, Box::new(crate::win::Win), dir.0.join("journal.json"));
        assert_eq!(e.status_of("t").unwrap().state, State::Off);
        assert_eq!(e.apply("t").unwrap().changed, 5);
        assert_eq!(e.status_of("t").unwrap().state, State::On);
        assert!(reg::key_exists(&p(r"new\deep\er")).unwrap());
        let e = Engine::new(cat, Box::new(crate::win::Win), dir.0.join("journal.json"));
        assert!(e.undo("t").unwrap().failed.is_empty());
        assert_eq!(look(), before);
        assert_eq!(before.1, ["one"]);
    }
}
