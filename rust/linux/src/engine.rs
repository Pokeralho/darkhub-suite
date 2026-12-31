//! Applies and undoes tweaks, with the promises of the Windows engine (`crates/optimizer/src/engine.rs`):
//! - what was there is on the disk, in the journal, before anything changes; what cannot be read is not changed;
//! - all or nothing: when a part fails, what was already written goes back;
//! - everything is read back, and success is only said then;
//! - a journal that cannot be read stops everything, and one DarkHub at a time writes it.
//!
//! No two tweaks share a path (a test keeps it so), so a record has one owner.
use crate::pc::Pc;
use crate::tree::{Tree, under};
use crate::tweaks::{self, Plan, Scope, Tweak, When};
use crate::{Msg, msg};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Record {
    pub tweak: String,
    pub path: String,
    #[serde(default)]
    pub file: bool,
    /// None: the file did not exist.
    pub prev: Option<String>,
    pub want: String,
    /// Topmost folder that had to be created.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made: Option<String>,
    /// The start of the PC in which it was written.
    #[serde(default)]
    pub boot: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Journal {
    version: u32,
    records: Vec<Record>,
}
const VERSION: u32 = 1;

#[derive(Clone, PartialEq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    On,
    /// How many of its values are as we left them, of how many.
    Partial(usize, usize),
    Off,
    /// Not for this PC; why.
    Absent(Msg),
    Unknown(Msg),
}

#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Status {
    pub state: State,
    /// There is something to undo.
    pub ours: bool,
    /// Written, and waiting for the PC to restart.
    pub pending: bool,
}

/// One write, done or (in a dry run) to be done. `None`: no file.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Change {
    pub path: String,
    pub from: Option<String>,
    pub to: Option<String>,
}

/// Who runs this, for the real system. `Any`: a tree of files somewhere else.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Who {
    Root,
    User,
    Any,
}

pub struct Engine {
    pub tree: Tree,
    pub pc: Pc,
    pub who: Who,
}

/// What DarkHub recorded, still in force.
type Records = Vec<Record>;

impl Engine {
    pub fn new(tree: Tree, who: Who, env: &dyn Fn(&str) -> Option<String>) -> Self {
        let pc = Pc::read(&tree, env);
        Self { tree, pc, who }
    }

    fn dir(scope: Scope) -> &'static str {
        match scope {
            Scope::System => "/var/lib/darkhub",
            Scope::User => "~/.local/state/darkhub",
        }
    }

    pub fn journal(scope: Scope) -> String {
        format!("{}/linux-journal.json", Self::dir(scope))
    }

    /// The file stays as it is when it cannot be understood: it is the only way back.
    fn load(&self, scope: Scope) -> Result<Records, Msg> {
        let path = Self::journal(scope);
        let Some(text) = self.tree.get(&path)? else { return Ok(vec![]) };
        let j: Journal = serde_json::from_str(&text).map_err(|e| {
            msg(
                format!("O registro do que foi mudado está ilegível e nada será alterado: {path} ({e})"),
                format!("The record of what was changed cannot be read, so nothing will change: {path} ({e})"),
            )
        })?;
        if j.version > VERSION {
            return Err(msg("O registro é de um DarkHub mais novo: atualize este.", "The record comes from a newer DarkHub: update this one."));
        }
        // what only lasts until a restart is already gone
        Ok(j.records.into_iter().filter(|r| !(tweaks::get(&r.tweak).is_some_and(|t| t.when == When::Session) && self.restarted(r))).collect())
    }

    fn restarted(&self, r: &Record) -> bool {
        !r.boot.is_empty() && !self.pc.boot.is_empty() && r.boot != self.pc.boot
    }

    fn save(&self, scope: Scope, records: &[Record]) -> Result<(), Msg> {
        let j = Journal { version: VERSION, records: records.to_vec() };
        self.tree.put(&Self::journal(scope), &serde_json::to_string_pretty(&j).map_err(|e| msg(e.to_string(), e.to_string()))?)
    }

    fn may_write(&self, t: &Tweak) -> Result<(), Msg> {
        match (self.who, t.scope) {
            (Who::User, Scope::System) => Err(msg("Isto muda o sistema: rode com sudo.", "This changes the system: run it with sudo.")),
            (Who::Root, Scope::User) => Err(msg("Isto é do seu usuário: rode sem sudo.", "This belongs to your user: run it without sudo.")),
            _ => Ok(()),
        }
    }

    /// Held while something changes: a second DarkHub would write over the records of this one.
    fn turn(&self, scope: Scope) -> Result<File, Msg> {
        let path = format!("{}/lock", Self::dir(scope));
        let real = self.tree.real(&path);
        let open = || {
            std::fs::create_dir_all(real.parent().unwrap_or(&real))?;
            OpenOptions::new().write(true).create(true).truncate(false).open(&real)
        };
        let f = open().map_err(|e| msg(format!("{path}: {e}"), format!("{path}: {e}")))?;
        f.try_lock().map_err(|_| msg("Outro DarkHub está mudando algo agora.", "Another DarkHub is changing something now."))?;
        Ok(f)
    }

    fn plan(&self, t: &Tweak) -> Plan {
        if t.scope == Scope::User && self.tree.home.is_none() {
            return Plan::No(msg("É do seu usuário: rode sem sudo (ou diga --home).", "It belongs to your user: run without sudo (or say --home)."));
        }
        (t.plan)(&self.pc, &self.tree)
    }

    /// Live values are compared without the line end that the kernel adds.
    fn now(&self, path: &str, file: bool) -> Result<Option<String>, Msg> {
        let v = self.tree.get(path)?;
        Ok(if file { v } else { v.map(|v| v.trim().to_string()) })
    }

    pub fn status(&self) -> Vec<(&'static Tweak, Status)> {
        let (system, user) = (self.load(Scope::System), self.load(Scope::User));
        tweaks::TWEAKS.iter().map(|t| (t, self.judge(t, if t.scope == Scope::System { &system } else { &user }))).collect()
    }

    pub fn status_of(&self, t: &Tweak) -> Status {
        self.judge(t, &self.load(t.scope))
    }

    fn judge(&self, t: &Tweak, records: &Result<Records, Msg>) -> Status {
        let mut s = Status { state: State::Off, ours: false, pending: false };
        let all = match records {
            Ok(r) => r,
            Err(e) => {
                s.state = State::Unknown(e.clone());
                return s;
            }
        };
        let mine: Vec<&Record> = all.iter().filter(|r| r.tweak == t.id).collect();
        s.ours = !mine.is_empty();
        let plan = self.plan(t);
        if s.ours {
            let mut on = 0;
            for r in &mine {
                match self.now(&r.path, r.file) {
                    Ok(v) => on += usize::from(v.as_ref() == Some(&r.want)),
                    Err(e) => {
                        s.state = State::Unknown(e);
                        return s;
                    }
                }
            }
            s.state = match on {
                0 => State::Off,
                n if n == mine.len() => State::On,
                n => State::Partial(n, mine.len()),
            };
            s.pending = on > 0 && t.when == When::Restart && !mine.iter().any(|r| self.restarted(r)) && !matches!(plan, Plan::Set { already: true, .. });
            return s;
        }
        s.state = match plan {
            Plan::No(why) => State::Absent(why),
            Plan::Set { already: true, .. } => State::On,
            Plan::Set { .. } => State::Off,
        };
        s
    }

    /// Sets everything the tweak asks for, or, in a dry run, says what that would be. An empty list: it was already on.
    pub fn apply(&self, t: &Tweak, dry: bool) -> Result<Vec<Change>, Msg> {
        if !dry {
            self.may_write(t)?;
        }
        let _turn = if dry { None } else { Some(self.turn(t.scope)?) };
        let before = self.load(t.scope)?;
        let ours = before.iter().any(|r| r.tweak == t.id);
        let wants = match self.plan(t) {
            Plan::No(why) => return Err(why),
            Plan::Set { already: true, .. } if !ours => return Ok(vec![]),
            Plan::Set { wants, .. } => wants,
        };
        // nothing changed yet: whatever cannot be read, or belongs to somebody else, stops here
        let (mut after, mut todo) = (before.clone(), vec![]);
        for w in wants {
            if !t.may_touch(&w.path) {
                return Err(msg(format!("{}: fora do que este ajuste pode mudar", w.path), format!("{}: outside of what this tweak may change", w.path)));
            }
            let now = self.now(&w.path, w.file)?;
            let old = before.iter().find(|r| r.path == w.path);
            if now.is_none() && !w.file {
                return Err(msg(format!("{}: não existe neste PC", w.path), format!("{}: not on this PC", w.path)));
            }
            if w.file && (self.tree.is_link(&w.path) || now.is_some() && old.map(|r| &r.want) != now.as_ref()) {
                return Err(self.foreign(&w.path));
            }
            if now.as_ref() == Some(&w.to) {
                // a value that was already so needs no undo, except where the kernel moves it with another one of the tweak
                if old.is_none() && w.file {
                    return Err(self.foreign(&w.path));
                }
            } else {
                todo.push((w.clone(), now.clone()));
            }
            after.retain(|r| r.path != w.path);
            after.push(Record {
                tweak: t.id.into(),
                file: w.file,
                prev: match old {
                    // still ours: what was there before the first time is what the user wants back
                    Some(r) if w.file || now.as_ref() == Some(&r.want) => r.prev.clone(),
                    _ => now,
                },
                made: if w.file { self.made(&w.path, &before, old) } else { None },
                want: w.to,
                path: w.path,
                boot: self.pc.boot.clone(),
            });
        }
        let changes = todo.iter().map(|(w, now)| Change { path: w.path.clone(), from: now.clone(), to: Some(w.to.clone()) }).collect();
        if dry || todo.is_empty() {
            return Ok(changes);
        }
        self.save(t.scope, &after)?;
        let mut failed = None;
        for (w, _) in &todo {
            failed = self.write(w.file, &w.path, Some(&w.to)).err();
            if failed.is_some() {
                break;
            }
        }
        for (w, _) in &todo {
            if failed.is_some() {
                break;
            }
            failed = self.kept(w.file, &w.path, Some(&w.to)).err();
        }
        let Some(mut why) = failed else { return Ok(changes) };
        // every value as it was found; a record stays for what did not go back, so that undoing can be tried again
        let mut left = before.clone();
        for (w, now) in &todo {
            if let Err(e) = self.put_back(w.file, &w.path, now.as_ref()) {
                why = msg(format!("{}. Não voltou: {}", why.pt, e.pt), format!("{}. Not restored: {}", why.en, e.en));
                left.retain(|r| r.path != w.path);
                left.extend(after.iter().filter(|r| r.path == w.path).cloned());
            } else if let Some(made) = after.iter().find(|r| r.path == w.path && now.is_none()).and_then(|r| r.made.as_ref()) {
                self.tree.drop_dirs(&w.path, made);
            }
        }
        if let Err(e) = self.save(t.scope, &left) {
            why = msg(format!("{}. {}", why.pt, e.pt), format!("{}. {}", why.en, e.en));
        }
        Err(why)
    }

    /// Puts back exactly what was there. A file of ours that somebody edited stays, unless `force`.
    pub fn undo(&self, t: &Tweak, dry: bool, force: bool) -> Result<Vec<Change>, Msg> {
        if !dry {
            self.may_write(t)?;
        }
        let _turn = if dry { None } else { Some(self.turn(t.scope)?) };
        let mut records = self.load(t.scope)?;
        // in the order in which it was applied: one value may only accept to change after another
        let mine: Records = records.iter().filter(|r| r.tweak == t.id).cloned().collect();
        if mine.is_empty() {
            return Err(msg("O DarkHub não mudou isto.", "DarkHub did not change this."));
        }
        let mut changes = vec![];
        let mut todo = vec![];
        for r in mine {
            if !t.may_touch(&r.path) {
                return Err(msg(format!("{}: fora do que este ajuste pode mudar", r.path), format!("{}: outside of what this tweak may change", r.path)));
            }
            let now = self.now(&r.path, r.file)?;
            if r.file && !force && (self.tree.is_link(&r.path) || now.as_ref().is_some_and(|n| *n != r.want)) {
                return Err(msg(
                    format!("{} foi editado depois do DarkHub e não será apagado. Para apagar mesmo assim, use --force.", r.path),
                    format!("{} was edited after DarkHub and will not be deleted. To delete it anyway, use --force.", r.path),
                ));
            }
            if now != r.prev && (r.file || now.is_some()) {
                changes.push(Change { path: r.path.clone(), from: now, to: r.prev.clone() });
            }
            todo.push(r);
        }
        if dry {
            return Ok(changes);
        }
        let mut failed: Vec<Msg> = vec![];
        for r in todo {
            match self.put_back(r.file, &r.path, r.prev.as_ref()) {
                Ok(()) => {
                    if let Some(made) = &r.made {
                        self.tree.drop_dirs(&r.path, made);
                    }
                    records.retain(|x| x.path != r.path);
                }
                Err(e) => failed.push(e),
            }
        }
        if records.is_empty() {
            self.tree.remove(&Self::journal(t.scope))?;
        } else {
            self.save(t.scope, &records)?;
        }
        if failed.is_empty() {
            return Ok(changes);
        }
        let join = |pt: bool| failed.iter().map(|m| m.get(pt)).collect::<Vec<_>>().join("; ");
        Err(msg(join(true), join(false)))
    }

    fn write(&self, file: bool, path: &str, to: Option<&String>) -> Result<(), Msg> {
        match to {
            Some(v) if file => self.tree.put(path, v),
            Some(v) => self.tree.set_live(path, v),
            None => self.tree.remove(path),
        }
    }

    fn kept(&self, file: bool, path: &str, to: Option<&String>) -> Result<(), Msg> {
        if self.now(path, file)?.as_ref() == to {
            return Ok(());
        }
        Err(msg(format!("{path}: o sistema não manteve o valor"), format!("{path}: the system did not keep the value")))
    }

    fn put_back(&self, file: bool, path: &str, prev: Option<&String>) -> Result<(), Msg> {
        let now = self.now(path, file)?;
        // already there, or the thing itself is gone (core turned off, module unloaded)
        if now.as_ref() == prev || !file && now.is_none() {
            return Ok(());
        }
        self.write(file, path, prev)?;
        self.kept(file, path, prev)
    }

    fn made(&self, path: &str, before: &[Record], old: Option<&Record>) -> Option<String> {
        // a folder that DarkHub created for another file counts for this one too: the last to leave removes it
        let mine = before.iter().filter_map(|r| r.made.as_deref()).filter(|m| under(path, m)).min_by_key(|m| m.len());
        mine.map(Into::into).or_else(|| self.tree.missing_dir(path)).or_else(|| old.and_then(|r| r.made.clone()))
    }

    fn foreign(&self, path: &str) -> Msg {
        msg(
            format!("{path} já existe e não foi o DarkHub que o deixou assim. Nada mudou: confira esse arquivo antes."),
            format!("{path} already exists and DarkHub did not leave it like that. Nothing changed: check that file first."),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::*;

    fn t(id: &str) -> &'static Tweak {
        tweaks::get(id).unwrap()
    }
    const GOV: &str = "/sys/devices/system/cpu/cpufreq/policy0/scaling_governor";
    const EPP: &str = "/sys/devices/system/cpu/cpufreq/policy0/energy_performance_preference";

    /// Every tweak that the PC takes, alone and then all together: the tree ends exactly as it was.
    #[test]
    fn undo_gives_back_every_byte() {
        for (name, make) in [("arch", arch as fn(&str) -> Tree), ("bazzite", bazzite), ("debian", debian)] {
            let e = engine(make(&format!("undo-{name}")));
            let before = snapshot(&e.tree);
            let takes: Vec<_> = e.status().into_iter().filter(|(_, s)| s.state == State::Off).map(|(t, _)| t).collect();
            assert!(takes.len() >= 4, "{name}: {}", takes.len());
            for t in &takes {
                let dry = e.apply(t, true).unwrap();
                assert_eq!(snapshot(&e.tree), before, "{name} {}: a dry run writes nothing", t.id);
                assert_eq!(e.apply(t, false).unwrap(), dry, "{name} {}", t.id);
                let s = e.status_of(t);
                assert_eq!((s.state, s.ours, s.pending), (State::On, true, t.when == When::Restart), "{name} {}", t.id);
                assert_eq!(e.apply(t, false).unwrap(), [], "{name} {}: twice changes nothing", t.id);
                e.undo(t, false, false).unwrap();
                assert_eq!(snapshot(&e.tree), before, "{name} {}", t.id);
                assert!(e.undo(t, false, false).is_err());
            }
            for t in &takes {
                e.apply(t, false).unwrap();
            }
            // first in, first out: a folder made by the first one is removed by the last one
            for t in &takes {
                e.undo(t, false, false).unwrap();
            }
            assert_eq!(snapshot(&e.tree), before, "{name}: all together");
        }
    }

    #[test]
    fn a_refused_write_takes_everything_back() {
        let mut tree = arch("refused");
        tree.kernel = Some(Box::new(|_, p, _| p.ends_with("page-cluster").then(|| Err(msg("não", "no")))));
        let e = engine(tree);
        // the zram values of this PC are the ones of the kernel
        set(&e.tree, "/proc/sys/vm/swappiness", "60\n");
        let before = snapshot(&e.tree);
        assert_eq!(e.apply(t("zram-swap"), false), Err(msg("não", "no")));
        assert_eq!(snapshot(&e.tree), before);
        assert!(!e.status_of(t("zram-swap")).ours);
    }

    #[test]
    fn a_value_that_does_not_stay_is_not_a_success() {
        let mut tree = arch("silent");
        tree.kernel = Some(Box::new(|_, p, _| p.ends_with("max_map_count").then_some(Ok(()))));
        let e = engine(tree);
        let before = snapshot(&e.tree);
        assert!(e.apply(t("map-count"), false).unwrap_err().en.contains("did not keep"));
        assert_eq!(snapshot(&e.tree), before);
    }

    /// As in amd-pstate.c and intel_pstate.c: with the performance governor, the preference takes no other value.
    #[test]
    fn cpu_goes_back_in_the_order_of_the_kernel() {
        let mut tree = arch("cpu");
        tree.kernel = Some(Box::new(|t, p, v| {
            let gov = p.replace("energy_performance_preference", "scaling_governor");
            (gov != p && v != "performance" && t.value(&gov).as_deref() == Some("performance")).then(|| Err(msg("EBUSY", "EBUSY")))
        }));
        let e = engine(tree);
        e.apply(t("cpu-performance"), false).unwrap();
        assert_eq!((e.tree.value(GOV).as_deref(), e.tree.value(EPP).as_deref()), (Some("performance"), Some("performance")));
        e.undo(t("cpu-performance"), false, false).unwrap();
        assert_eq!((e.tree.value(GOV).as_deref(), e.tree.value(EPP).as_deref()), (Some("powersave"), Some("balance_performance")));
    }

    #[test]
    fn after_a_restart() {
        let e = engine(arch("restart"));
        e.apply(t("cpu-performance"), false).unwrap();
        e.apply(t("trim"), false).unwrap();
        assert!(e.status_of(t("trim")).pending);
        // the PC starts again: the kernel forgot the governor, and the user chose another one
        set(&e.tree, "/proc/sys/kernel/random/boot_id", "second\n");
        set(&e.tree, GOV, "schedutil\n");
        let e = engine(e.tree);
        let s = e.status_of(t("cpu-performance"));
        assert_eq!((s.state, s.ours), (State::Off, false));
        assert!(e.undo(t("cpu-performance"), false, false).is_err());
        assert_eq!(e.tree.value(GOV).as_deref(), Some("schedutil"));
        let s = e.status_of(t("trim"));
        assert_eq!((s.state, s.ours, s.pending), (State::On, true, false));
        e.undo(t("trim"), false, false).unwrap();
    }

    #[test]
    fn files_of_others_are_not_touched() {
        let e = engine(arch("foreign"));
        let f = "/etc/sysctl.d/90-darkhub-map-count.conf";
        set(&e.tree, f, "vm.max_map_count = 5\n");
        let before = snapshot(&e.tree);
        assert!(e.apply(t("map-count"), true).is_err() && e.apply(t("map-count"), false).is_err());
        assert_eq!(snapshot(&e.tree), before);
        e.tree.remove(f).unwrap();
        // edited after DarkHub: stays, until told
        e.apply(t("map-count"), false).unwrap();
        set(&e.tree, f, "vm.max_map_count = 2000000\n");
        assert_eq!(e.status_of(t("map-count")).state, State::Partial(1, 2));
        assert!(e.undo(t("map-count"), false, false).unwrap_err().en.contains("--force"));
        assert_eq!(e.tree.value("/proc/sys/vm/max_map_count").as_deref(), Some("1048576"), "nothing was undone by half");
        e.undo(t("map-count"), false, true).unwrap();
        assert!(!e.tree.exists(f));
        assert_eq!(e.tree.value("/proc/sys/vm/max_map_count").as_deref(), Some("65530"));
    }

    #[test]
    fn a_broken_or_forged_journal_changes_nothing() {
        let e = engine(arch("journal"));
        let j = Engine::journal(Scope::System);
        set(&e.tree, &j, "{ half");
        let before = snapshot(&e.tree);
        assert!(matches!(e.status_of(t("trim")).state, State::Unknown(_)));
        assert!(e.apply(t("trim"), false).is_err() && e.undo(t("trim"), false, true).is_err());
        assert_eq!((snapshot(&e.tree), e.tree.value(&j).as_deref()), (before, Some("{ half")));
        // the user's own journal is another one
        assert_eq!(e.status_of(t("mesa-cache")).state, State::Off);
        set(&e.tree, "/etc/shadow", "secret");
        set(&e.tree, &j, r#"{"version":1,"records":[{"tweak":"trim","path":"/etc/shadow","file":true,"prev":null,"want":"secret"}]}"#);
        assert!(e.undo(t("trim"), false, true).unwrap_err().en.contains("outside"));
        assert_eq!(e.tree.value("/etc/shadow").as_deref(), Some("secret"));
        set(&e.tree, &j, r#"{"version":2,"records":[]}"#);
        assert!(e.apply(t("trim"), false).unwrap_err().en.contains("newer"));
    }

    #[test]
    fn rights_and_turns() {
        let mut e = engine(arch("rights"));
        let before = snapshot(&e.tree);
        e.who = Who::User;
        assert!(e.apply(t("trim"), false).unwrap_err().en.contains("sudo"));
        assert!(!e.apply(t("trim"), true).unwrap().is_empty(), "anyone may look");
        e.who = Who::Root;
        assert!(e.apply(t("mesa-cache"), false).unwrap_err().en.contains("without sudo"));
        let other = e.turn(Scope::System).unwrap();
        assert!(e.apply(t("trim"), false).unwrap_err().en.contains("Another"));
        assert_eq!(snapshot(&e.tree), before);
        drop(other);
        e.apply(t("trim"), false).unwrap();
    }
}
