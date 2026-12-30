//! Cores per game: a preference given to the process of the game while it runs (CPU sets, which Windows may still leave when
//! it has to, unlike an affinity). The thread that watches exists only while there is a rule.
use crate::cpu::{Choice, Cpu};
use crate::games::{self, Game};
use dh_core::settings;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

const FILE: &str = "tuning-cores";
const EVERY: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub game: Game,
    pub choice: Choice,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub on: bool,
    pub rules: Vec<Rule>,
    /// Programs that the person chose by hand and are not in the library.
    pub chosen: Vec<Game>,
}
impl Default for Config {
    fn default() -> Self {
        Self { on: true, rules: vec![], chosen: vec![] }
    }
}
impl Config {
    pub fn rule(&self, exe: &str) -> Option<&Rule> {
        self.rules.iter().find(|r| r.game.exe.eq_ignore_ascii_case(exe))
    }
    pub fn set(&mut self, game: &Game, choice: Choice) {
        self.rules.retain(|r| !r.game.exe.eq_ignore_ascii_case(&game.exe));
        if choice != Choice::All {
            self.rules.push(Rule { game: game.clone(), choice });
        }
    }
    /// Takes a program that the person chose off the list, with its rule.
    pub fn forget(&mut self, exe: &str) {
        self.rules.retain(|r| !r.game.exe.eq_ignore_ascii_case(exe));
        self.chosen.retain(|g| !g.exe.eq_ignore_ascii_case(exe));
    }
    fn works(&self) -> bool {
        self.on && !self.rules.is_empty()
    }
}

/// Its number may be used again; together with when it started it is one only.
type Key = (u32, i64);

/// What a rule is doing now.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// Set, and Windows confirmed it.
    Set,
    Guarded,
    /// The game chose its cores itself.
    Own,
    Failed(String),
}

/// The programs of the PC, or made-up ones.
pub trait Programs: Send {
    fn list(&mut self) -> Option<Vec<(Key, String)>>;
    fn path(&self, k: Key) -> Option<String>;
    fn sets(&self, k: Key) -> Result<Vec<u32>, String>;
    /// Empty: no preference.
    fn give(&self, k: Key, ids: &[u32]) -> Result<(), String>;
    fn guarded(&self, exe: &str) -> bool;
}

/// Is this path of the rule? Its program, or another one in the folder where the store put the game.
fn of(r: &Rule, path: &str) -> bool {
    let below = |dir: &str| {
        let dir = dir.trim_end_matches('\\');
        // a drive alone would be every program on it
        dir.len() > 3 && path.len() > dir.len() && path.is_char_boundary(dir.len()) && path[..dir.len()].eq_ignore_ascii_case(dir) && path.as_bytes()[dir.len()] == b'\\'
    };
    path.eq_ignore_ascii_case(&r.game.exe) || below(&r.game.dir)
}

/// What the watcher knows from one look to the next.
#[derive(Default)]
struct Watch {
    seen: HashSet<Key>,
    /// Programs and folders of the rules of the last look.
    places: Vec<(String, String)>,
    /// Processes of the rules: the program of the rule, and what was given to it.
    held: HashMap<Key, (String, String, Vec<u32>)>,
    states: HashMap<Key, State>,
}
impl Watch {
    /// One look. The rules may be other ones than in the last.
    fn step(&mut self, cpu: &Cpu, rules: &[Rule], p: &mut dyn Programs) {
        let Some(list) = p.list() else { return };
        let there: HashSet<Key> = list.iter().map(|x| x.0).collect();
        self.held.retain(|k, _| there.contains(k));
        self.states.retain(|k, _| there.contains(k));
        self.seen.retain(|k| there.contains(k));
        let places: Vec<_> = rules.iter().map(|r| (r.game.exe.clone(), r.game.dir.clone())).collect();
        if places != self.places {
            // a new rule may be for a game that is already open
            self.seen = self.held.keys().copied().collect();
            self.places = places;
        }
        for (k, name) in &list {
            // only once for each process: opening all of them every time would cost more than this gives
            if self.seen.contains(k) || !rules.iter().any(|r| !r.game.dir.is_empty() || games::file_name(&r.game.exe).eq_ignore_ascii_case(name)) {
                continue;
            }
            self.seen.insert(*k);
            let Some(path) = p.path(*k) else { continue };
            if let Some(r) = rules.iter().find(|r| of(r, &path)) {
                self.held.insert(*k, (r.game.exe.clone(), path, vec![]));
            }
        }
        let keys: Vec<Key> = self.held.keys().copied().collect();
        for k in keys {
            let Some((exe, path, given)) = self.held.get(&k).cloned() else { continue };
            let want = rules.iter().find(|r| r.game.exe == exe).map(|r| cpu.ids(r.choice)).unwrap_or_default();
            if want.is_empty() {
                self.free(k, p);
                continue;
            }
            if given == want || self.states.get(&k).is_some_and(|s| *s != State::Set) {
                continue;
            }
            let s = if p.guarded(&path) {
                State::Guarded
            } else {
                match p.sets(k) {
                    // ours from before a crash of DarkHub are the same ones
                    Ok(now) if !now.is_empty() && now != given && now != want => State::Own,
                    Ok(_) => match p.give(k, &want).and_then(|()| p.sets(k)) {
                        Ok(now) if now == want => State::Set,
                        Ok(_) => State::Failed(String::new()),
                        Err(e) => State::Failed(e),
                    },
                    Err(e) => State::Failed(e),
                }
            };
            if s == State::Set {
                self.held.insert(k, (exe, path, want));
            }
            self.states.insert(k, s);
        }
    }
    /// Gives a process back its own choice, only when what it has is still what was given here.
    fn free(&mut self, k: Key, p: &dyn Programs) {
        if let Some((_, _, given)) = self.held.remove(&k) && !given.is_empty() && p.sets(k).is_ok_and(|now| now == given) {
            let _ = p.give(k, &[]); // it closed meanwhile
        }
        self.states.remove(&k);
    }
    fn free_all(&mut self, p: &dyn Programs) {
        for k in self.held.keys().copied().collect::<Vec<_>>() {
            self.free(k, p);
        }
        // the rules may come back before the thread ends: the games still open are new to it then
        *self = Self::default();
    }
    /// For each rule with an open program: the best of its processes.
    fn told(&self) -> HashMap<String, State> {
        let mut m: HashMap<String, State> = HashMap::new();
        for (k, s) in &self.states {
            let Some((exe, ..)) = self.held.get(k) else { continue };
            if *s == State::Set || !m.contains_key(exe) {
                m.insert(exe.clone(), s.clone());
            }
        }
        m
    }
}

#[derive(Default)]
struct Shared {
    config: Config,
    loaded: bool,
    states: HashMap<String, State>,
    thread: Option<std::thread::JoinHandle<()>>,
    stop: bool,
}
#[derive(Default)]
pub struct Engine(Mutex<Shared>, Condvar);
impl Engine {
    fn get(&self) -> MutexGuard<'_, Shared> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn config(&self) -> Config {
        self.get().config.clone()
    }
    pub fn state(&self, exe: &str) -> Option<State> {
        self.get().states.get(exe).cloned()
    }
    /// Reads the rules once. Small file, but not from `show`.
    pub fn load(&self) {
        let c: Config = settings::load(FILE);
        let mut s = self.get();
        if !s.loaded {
            (s.config, s.loaded) = (c, true);
        }
    }
    /// Takes the new rules at once and saves them.
    pub fn set(self: &Arc<Self>, c: Config, wake: impl Fn() + Send + 'static) {
        settings::save_later(FILE, &c);
        let mut s = self.get();
        (s.config, s.loaded) = (c, true);
        drop(s);
        self.1.notify_all();
        self.begin(wake);
    }
    /// Watches the programs of this PC, when there is a rule.
    pub fn begin(self: &Arc<Self>, wake: impl Fn() + Send + 'static) {
        self.watch(wake, || Box::new(Windows::default()), crate::cpu::read);
    }
    /// Starts the thread when there is something to do and none is running. It ends by itself.
    pub fn watch(self: &Arc<Self>, wake: impl Fn() + Send + 'static, programs: impl FnOnce() -> Box<dyn Programs> + Send + 'static, cpu: impl FnOnce() -> Option<Cpu> + Send + 'static) {
        let mut s = self.get();
        if !s.config.works() || s.thread.is_some() {
            return;
        }
        s.stop = false;
        let me = self.clone();
        s.thread = Some(std::thread::spawn(move || {
            dh_core::work::quiet();
            let (mut p, cpu) = (programs(), cpu().unwrap_or_default());
            let mut w = Watch::default();
            loop {
                let (rules, go) = {
                    let s = me.get();
                    (s.config.rules.clone(), s.config.works() && !s.stop)
                };
                if go {
                    w.step(&cpu, &rules, &mut *p);
                } else {
                    w.free_all(&*p);
                }
                let told = w.told();
                let old = std::mem::replace(&mut me.get().states, told.clone());
                if old != told {
                    wake();
                }
                let mut s = me.get();
                if !go {
                    // asked under the lock: a rule made in this very moment is seen here or starts another thread
                    if s.stop || !s.config.works() {
                        s.thread = None;
                        return;
                    }
                    continue;
                }
                // waits without the lock; a change of the rules wakes it. One that came during the look is seen here
                if s.config.rules == rules && s.config.works() && !s.stop {
                    drop(self::wait(&me.1, s));
                }
            }
        }));
    }
    /// Every process gets its own choice back before this returns.
    pub fn stop(&self) {
        let t = {
            let mut s = self.get();
            s.stop = true;
            s.thread.take()
        };
        self.1.notify_all();
        if let Some(t) = t {
            let _ = t.join();
        }
    }
}
fn wait<'a>(c: &Condvar, s: MutexGuard<'a, Shared>) -> MutexGuard<'a, Shared> {
    c.wait_timeout(s, EVERY).map_or_else(|e| e.into_inner().0, |r| r.0)
}

/// The real ones.
#[derive(Default)]
pub struct Windows {
    room: Vec<u64>,
}
#[repr(C)]
struct Name {
    len: u16,
    max: u16,
    text: *const u16,
}
/// The start of SYSTEM_PROCESS_INFORMATION, as crates/system/src/pulse.rs reads it.
#[repr(C)]
struct Info {
    next: u32,
    _threads: u32,
    _own: i64,
    _faults: [u32; 2],
    _cycles: u64,
    start: i64,
    _times: [i64; 2],
    name: Name,
    _priority: i32,
    pid: usize,
}
#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn NtQuerySystemInformation(class: u32, out: *mut core::ffi::c_void, len: u32, need: *mut u32) -> i32;
}

struct Handle(windows::Win32::Foundation::HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { windows::Win32::Foundation::CloseHandle(self.0) };
    }
}
/// The process, only while it is the same one.
fn open((pid, start): Key, more: windows::Win32::System::Threading::PROCESS_ACCESS_RIGHTS) -> Result<Handle, String> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::*;
    unsafe {
        let h = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | more, false, pid).map_err(|e| e.message())?);
        let mut t = [FILETIME::default(); 4];
        let [a, b, c, d] = &mut t;
        GetProcessTimes(h.0, a, b, c, d).map_err(|e| e.message())?;
        if (i64::from(t[0].dwHighDateTime) << 32 | i64::from(t[0].dwLowDateTime)) == start { Ok(h) } else { Err("closed".into()) }
    }
}
impl Programs for Windows {
    /// Every process in one call, in some milliseconds and without opening any of them.
    fn list(&mut self) -> Option<Vec<(Key, String)>> {
        const PROCESSES: u32 = 5;
        const SHORT: i32 = 0xC000_0004_u32 as i32;
        let mut need = 0;
        for n in 1.. {
            self.room.resize(self.room.len().max(need as usize / 8 + (32 << 10)), 0);
            match unsafe { NtQuerySystemInformation(PROCESSES, self.room.as_mut_ptr().cast(), (self.room.len() * 8) as u32, &mut need) } {
                0 => break,
                SHORT if n < 5 => {}
                _ => return None,
            }
        }
        let (mut p, mut l) = (self.room.as_ptr().cast::<u8>(), vec![]);
        loop {
            // Windows filled the room with these, one after the other, and says where the next one is
            let i = unsafe { &*p.cast::<Info>() };
            if !i.name.text.is_null() {
                let name = unsafe { std::slice::from_raw_parts(i.name.text, usize::from(i.name.len / 2)) };
                l.push(((i.pid as u32, i.start), String::from_utf16_lossy(name)));
            }
            if i.next == 0 {
                return Some(l);
            }
            p = unsafe { p.add(i.next as usize) };
        }
    }
    fn path(&self, k: Key) -> Option<String> {
        use windows::Win32::System::Threading::*;
        let h = open(k, PROCESS_ACCESS_RIGHTS(0)).ok()?;
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        unsafe { QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, windows::core::PWSTR(b.as_mut_ptr()), &mut n) }.ok()?;
        Some(String::from_utf16_lossy(&b[..n as usize]))
    }
    fn sets(&self, k: Key) -> Result<Vec<u32>, String> {
        use windows::Win32::System::Threading::*;
        let h = open(k, PROCESS_ACCESS_RIGHTS(0))?;
        let (mut b, mut n) = ([0u32; 1024], 0);
        if !unsafe { GetProcessDefaultCpuSets(h.0, Some(&mut b), &mut n) }.as_bool() {
            return Err(windows::core::Error::from_thread().message());
        }
        let mut l = b[..(n as usize).min(b.len())].to_vec();
        l.sort_unstable();
        Ok(l)
    }
    fn give(&self, k: Key, ids: &[u32]) -> Result<(), String> {
        use windows::Win32::System::Threading::*;
        let h = open(k, PROCESS_SET_LIMITED_INFORMATION)?;
        if unsafe { SetProcessDefaultCpuSets(h.0, (!ids.is_empty()).then_some(ids)) }.as_bool() { Ok(()) } else { Err(windows::core::Error::from_thread().message()) }
    }
    fn guarded(&self, exe: &str) -> bool {
        games::guarded(exe)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::made_up;

    /// Name, path, sets and whether it has an anti-cheat, for each process.
    type Made = HashMap<Key, (&'static str, &'static str, Vec<u32>, bool)>;
    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<Made>>, Arc<Mutex<u32>>);
    impl Programs for Fake {
        fn list(&mut self) -> Option<Vec<(Key, String)>> {
            Some(self.0.lock().unwrap().iter().map(|(k, v)| (*k, v.0.to_string())).collect())
        }
        fn path(&self, k: Key) -> Option<String> {
            *self.1.lock().unwrap() += 1;
            self.0.lock().unwrap().get(&k).map(|v| v.1.into())
        }
        fn sets(&self, k: Key) -> Result<Vec<u32>, String> {
            self.0.lock().unwrap().get(&k).map(|v| v.2.clone()).ok_or("closed".into())
        }
        fn give(&self, k: Key, ids: &[u32]) -> Result<(), String> {
            self.0.lock().unwrap().get_mut(&k).map(|v| v.2 = ids.to_vec()).ok_or("closed".into())
        }
        fn guarded(&self, exe: &str) -> bool {
            self.0.lock().unwrap().values().any(|v| v.1 == exe && v.3)
        }
    }
    fn game(exe: &str, dir: &str) -> Game {
        Game { name: "G".into(), exe: exe.into(), dir: dir.into(), guarded: None }
    }
    fn rule(exe: &str, dir: &str, choice: Choice) -> Rule {
        Rule { game: game(exe, dir), choice }
    }
    #[test]
    fn a_rule_from_the_start_of_the_game_to_its_end() {
        let cpu = made_up("7950X3D").unwrap();
        let mut p = Fake::default();
        let put = |p: &Fake, k: Key, name, path, sets, guard| _ = p.0.lock().unwrap().insert(k, (name, path, sets, guard));
        put(&p, (1, 1), "game.exe", r"D:\G\game.exe", vec![], false);
        put(&p, (2, 1), "game.exe", r"E:\other\game.exe", vec![], false);
        put(&p, (3, 1), "own.exe", r"D:\O\own.exe", vec![256], false);
        put(&p, (4, 1), "guard.exe", r"D:\V\guard.exe", vec![], true);
        let mut rules = vec![rule(r"d:\g\GAME.exe", "", Choice::Stacked), rule(r"D:\O\own.exe", "", Choice::Stacked), rule(r"D:\V\guard.exe", "", Choice::OneBlock)];
        let mut w = Watch::default();
        w.step(&cpu, &rules, &mut p);
        w.step(&cpu, &rules, &mut p);
        assert_eq!(*p.1.lock().unwrap(), 4, "each process is opened once");
        // a rule for a game that is already open
        put(&p, (5, 1), "late.exe", r"D:\L\late.exe", vec![], false);
        w.step(&cpu, &rules, &mut p);
        rules.push(rule(r"D:\L\late.exe", "", Choice::Stacked));
        w.step(&cpu, &rules, &mut p);
        assert_eq!(p.sets((5, 1)).unwrap().len(), 16);
        let v3d: Vec<u32> = (256..272).collect();
        assert_eq!([1, 2, 3, 4].map(|n| p.sets((n, 1)).unwrap()), [v3d, vec![], vec![256], vec![]], "never another program, one that chose by itself or one with an anti-cheat");
        assert_eq!((w.told()[r"d:\g\GAME.exe"].clone(), w.told()[r"D:\O\own.exe"].clone(), w.told()[r"D:\V\guard.exe"].clone()), (State::Set, State::Own, State::Guarded));
        // another choice while it runs, and then none
        rules[0].choice = Choice::OneBlock;
        w.step(&cpu, &rules, &mut p);
        assert_eq!(p.sets((1, 1)).unwrap()[0], 272);
        rules.remove(0);
        w.step(&cpu, &rules, &mut p);
        assert!(p.sets((1, 1)).unwrap().is_empty() && !w.told().contains_key(r"d:\g\GAME.exe"));
        // the rule comes back, and the number of the process goes to another program
        rules.push(rule(r"D:\G\game.exe", "", Choice::Stacked));
        w.step(&cpu, &rules, &mut p);
        assert_eq!(p.sets((1, 1)).unwrap().len(), 16);
        p.0.lock().unwrap().remove(&(1, 1));
        put(&p, (1, 9), "x.exe", r"D:\x.exe", vec![], false);
        w.step(&cpu, &rules, &mut p);
        w.free_all(&p);
        assert!([(1, 9), (5, 1)].iter().all(|k| p.sets(*k).unwrap().is_empty()) && p.sets((3, 1)).unwrap() == [256] && w.held.is_empty());
        w.step(&cpu, &rules, &mut p);
        assert_eq!(p.sets((5, 1)).unwrap().len(), 16, "paused and on again with the game open");
    }
    #[test]
    fn the_program_below_the_folder_of_the_game() {
        let r = rule(r"D:\Games\Big\Big.exe", r"D:\Games\Big", Choice::Fast);
        assert!(of(&r, r"d:\games\big\Bin\Win64\Big-Shipping.exe") && of(&r, r"D:\Games\Big\Big.exe"));
        assert!(!of(&r, r"D:\Games\Bigger\x.exe") && !of(&rule(r"D:\a.exe", r"D:\", Choice::Fast), r"D:\b.exe") && !of(&rule(r"D:\a.exe", "", Choice::Fast), r"D:\b.exe"));
        assert!(!of(&rule(r"D:\a.exe", r"D:\Açaí", Choice::Fast), r"D:\Aç\açaí\x.exe"));
    }
    #[test]
    fn rules_are_one_for_each_game() {
        let mut c = Config::default();
        c.set(&game(r"D:\a.exe", ""), Choice::Fast);
        c.set(&game(r"d:\A.exe", ""), Choice::OnePerCore);
        assert_eq!((c.rules.len(), c.rule(r"D:\A.EXE").unwrap().choice, c.works()), (1, Choice::OnePerCore, true));
        c.set(&game(r"D:\a.exe", ""), Choice::All);
        assert!(c.rules.is_empty() && !c.works());
    }
    #[test]
    fn the_thread_lives_only_while_there_is_a_rule() {
        let p = Fake::default();
        p.0.lock().unwrap().insert((1, 1), ("game.exe", r"D:\G\game.exe", vec![], false));
        let e = Arc::new(Engine::default());
        let start = |e: &Arc<Engine>| {
            let p = p.clone();
            e.watch(|| {}, move || Box::new(p), || made_up("14900K"));
        };
        start(&e);
        assert!(e.get().thread.is_none(), "nothing to do");
        e.get().config.set(&game(r"D:\G\game.exe", ""), Choice::Fast);
        start(&e);
        let until = |what: &dyn Fn() -> bool| {
            let t = std::time::Instant::now();
            while !what() {
                assert!(t.elapsed() < Duration::from_secs(20));
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        until(&|| e.state(r"D:\G\game.exe") == Some(State::Set));
        // the last rule goes: it gives back and ends without waiting for the next look
        let t = std::time::Instant::now();
        e.get().config.rules.clear();
        e.1.notify_all();
        until(&|| e.get().thread.is_none());
        assert!(p.sets((1, 1)).unwrap().is_empty() && t.elapsed() < Duration::from_millis(2500));
        // and closing DarkHub gives back too
        e.get().config.set(&game(r"D:\G\game.exe", ""), Choice::Fast);
        start(&e);
        until(&|| !p.sets((1, 1)).unwrap().is_empty());
        e.stop();
        assert!(p.sets((1, 1)).unwrap().is_empty());
    }
    /// A program of its own, never another one.
    #[test]
    fn a_real_process_takes_the_cores_and_gives_them_back() {
        let mut c = dh_core::proc::hidden(r"C:\Windows\System32\PING.EXE");
        let mut child = c.args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let mut w = Windows::default();
        let k = w.list().unwrap().into_iter().find(|(k, n)| k.0 == child.id() && n.eq_ignore_ascii_case("PING.EXE")).unwrap().0;
        let ids = crate::cpu::read().unwrap().ids(Choice::OnePerCore);
        let path = w.path(k).unwrap();
        let before = w.sets(k).unwrap();
        w.give(k, &ids).unwrap();
        let during = w.sets(k).unwrap();
        w.give(k, &[]).unwrap();
        let after = w.sets(k).unwrap();
        let wrong = w.give((k.0, k.1 + 1), &ids).is_err();
        child.kill().unwrap();
        let _ = child.wait();
        assert!(path.eq_ignore_ascii_case(r"C:\Windows\System32\PING.EXE"));
        assert_eq!((before, during, after, wrong), (vec![], ids, vec![], true));
    }
}
