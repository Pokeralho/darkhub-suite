//! What is running, read in one call, and who weighs on the program in use: who takes the processor from it, who sits on
//! memory without touching it, and who only asks for more. Nothing is changed here: `realtime` does what is decided.
use crate::memory;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::sync::LazyLock;
use std::time::Instant;

/// Seconds since DarkHub looked for the first time.
pub fn clock() -> f64 {
    static BIRTH: LazyLock<Instant> = LazyLock::new(Instant::now);
    BIRTH.elapsed().as_secs_f64()
}

/// A process: its number may be used again, together with when it started it is one only.
pub type Key = (u32, i64);

#[derive(Clone, Default, Debug)]
pub struct Seen {
    pub pid: u32,
    pub parent: u32,
    /// As Windows writes it, in units of 100 ns.
    pub start: i64,
    pub name: String,
    /// Processor time so far, in units of 100 ns.
    pub time: u64,
    /// In RAM now, with what it shares.
    pub set: u64,
    /// In RAM now and only its own: the number of the Task Manager.
    pub own: u64,
    /// All that it asked for, in RAM or not.
    pub private: u64,
}
impl Seen {
    pub fn key(&self) -> Key {
        (self.pid, self.start)
    }
}
#[derive(Default)]
pub struct Look {
    pub at: f64,
    /// Time that the processor did nothing, over all threads.
    pub idle: u64,
    pub procs: Vec<Seen>,
}

#[repr(C)]
struct Name {
    len: u16,
    max: u16,
    text: *const u16,
}
/// SYSTEM_PROCESS_INFORMATION; the threads that follow each one are skipped.
#[repr(C)]
struct Info {
    next: u32,
    threads: u32,
    own: i64,
    _faults: [u32; 2],
    _cycles: u64,
    start: i64,
    user: i64,
    kernel: i64,
    name: Name,
    _priority: i32,
    pid: usize,
    parent: usize,
    _handles: [u32; 2],
    _key: usize,
    _virtual: [usize; 2],
    _page_faults: u32,
    _peak: usize,
    set: usize,
    _pools: [usize; 4],
    _pagefile: [usize; 2],
    private: usize,
    _io: [i64; 6],
}
const _: () = assert!(size_of::<Info>() == 256);

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    pub fn NtQuerySystemInformation(class: u32, out: *mut c_void, len: u32, need: *mut u32) -> i32;
    pub fn NtSetSystemInformation(class: u32, data: *mut c_void, len: u32) -> i32;
    pub fn RtlAdjustPrivilege(which: u32, on: u8, thread: u8, was: *mut u8) -> i32;
}

/// Every process, in some milliseconds and without opening any of them.
pub fn look(room: &mut Vec<u64>) -> Option<Look> {
    const PROCESSES: u32 = 5;
    const SHORT: i32 = 0xC000_0004_u32 as i32;
    let mut need = 0;
    for _ in 0..5 {
        room.resize(room.len().max(need as usize / 8 + (32 << 10)), 0);
        match unsafe { NtQuerySystemInformation(PROCESSES, room.as_mut_ptr().cast(), (room.len() * 8) as u32, &mut need) } {
            0 => return Some(read(room)),
            SHORT => {}
            _ => return None,
        }
    }
    None
}
fn read(room: &[u64]) -> Look {
    let mut l = Look { at: clock(), ..Default::default() };
    let mut p = room.as_ptr().cast::<u8>();
    loop {
        // Windows filled the room with these, one after the other, and says where the next one is
        let i = unsafe { &*p.cast::<Info>() };
        let time = (i.user + i.kernel).max(0) as u64;
        if i.pid == 0 {
            l.idle = time;
        } else {
            let name = if i.name.text.is_null() { String::new() } else { String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(i.name.text, usize::from(i.name.len / 2)) }) };
            l.procs.push(Seen { pid: i.pid as u32, parent: i.parent as u32, start: i.start, name, time, set: i.set as u64, own: i.own.max(0) as u64, private: i.private as u64 });
        }
        if i.next == 0 {
            return l;
        }
        p = unsafe { p.add(i.next as usize) };
    }
}

/// What somebody may be talking, recording, sharing or playing with. Never held back nor emptied without a rule of the user.
const DELICATE: [&str; 30] = [
    "discord", "obs", "streamlabs", "teams", "ms-teams", "zoom", "skype", "slack", "telegram", "whatsapp", "spotify", "voicemeeter", "equalizerapo", "steelseries", "nvidia broadcast", "nvcontainer", "parsec", "sunshine", "anydesk", "rustdesk",
    "teamviewer", "vrserver", "vrcompositor", "easyanticheat", "beservice", "battleye", "vgc", "vgtray", "faceit", "rtss",
];
pub fn delicate(name: &str) -> bool {
    let n = name.to_lowercase();
    n.starts_with("darkhub") || DELICATE.iter().any(|d| n.starts_with(d))
}

/// What became of one program since it was first seen.
struct Track {
    time: u64,
    /// Of the whole processor, 0 to 100.
    cpu: f32,
    /// Looks in a row with a lot of it.
    hot: u32,
    /// Since when it does almost nothing.
    quiet: f64,
    held: Option<f64>,
    /// Windows does not let it be changed.
    locked: bool,
    /// Memory taken from it came right back: leave it alone until then.
    rest: f64,
    /// What it asked for, minute by minute.
    grew: VecDeque<(f64, u64)>,
}

/// What should be done after a look.
#[derive(Default, Debug)]
pub struct Step {
    /// Hold back, and how much of the processor each one was using.
    pub hold: Vec<(Key, String, f32)>,
    pub free: Vec<Key>,
    /// Programs that kept growing: how much, in how many minutes.
    pub leaks: Vec<(String, u64, u32)>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    InUse,
    Held,
    Working,
    /// For this many seconds.
    Still(u32),
}
/// One program, with all its processes.
#[derive(Clone, Debug)]
pub struct Heavy {
    pub name: String,
    pub count: usize,
    pub cpu: f32,
    pub mem: u64,
    pub state: State,
}

/// How long a program counts as in use after its window was the one in front.
const RECENT: f64 = 300.0;
/// Without work for this long, the memory of a program can go: it is not coming back to it at once.
const STILL: f64 = 60.0;
const GROWS: u64 = 1 << 30;

#[derive(Default)]
pub struct Mind {
    who: HashMap<Key, Track>,
    last: Option<(f64, u64)>,
    /// The whole processor, 0 to 100.
    pub cpu: Option<f32>,
    tight: u32,
    calm: u32,
    /// When each program, by name, was last in front.
    front: HashMap<String, f64>,
    /// In use now: the one in front, what it started, and what was in front lately.
    used: HashSet<Key>,
}
impl Mind {
    /// `keep`: names in lower case that a rule of the user protects. `threads` of the processor.
    pub fn step(&mut self, l: &Look, front: memory::Front, keep: &HashSet<String>, threads: usize) -> Step {
        let mut out = Step::default();
        let full = self.last.map(|(at, idle)| ((l.at - at) * 1e7 * threads as f64, idle, l.at - at)).filter(|f| f.2 > 0.2);
        // the PC slept, or was stuck: what came before says nothing about now
        let full = full.filter(|f| f.2 < 30.0);
        self.last = Some((l.at, l.idle));
        self.cpu = full.map(|(all, idle, _)| (100.0 - l.idle.saturating_sub(idle) as f64 / all * 100.0).clamp(0.0, 100.0) as f32);
        let alive: HashSet<Key> = l.procs.iter().map(Seen::key).collect();
        self.who.retain(|k, _| alive.contains(k));
        for p in &l.procs {
            let k = self.who.entry(p.key()).or_insert_with(|| Track { time: p.time, cpu: 0.0, hot: 0, quiet: l.at, held: None, locked: false, rest: 0.0, grew: VecDeque::new() });
            k.cpu = full.map_or(0.0, |f| (p.time.saturating_sub(k.time) as f64 / f.0 * 100.0) as f32);
            k.time = p.time;
            // one hundredth of one thread
            if k.cpu * threads as f32 > 1.0 {
                k.quiet = l.at;
            }
            if k.grew.back().is_none_or(|g| l.at - g.0 >= 60.0) {
                k.grew.push_back((l.at, p.private));
                if let Some((more, minutes)) = growing(&mut k.grew) && !memory::critical(&p.name) {
                    out.leaks.push((p.name.clone(), more, minutes));
                }
            }
        }
        self.see(l, front.pid);
        let limit = if front.whole { 60.0 } else { 80.0 };
        let share = if front.whole { 4.0 } else { 8.0 };
        let total = self.cpu.unwrap_or(0.0);
        self.tight = if total >= limit { self.tight + 1 } else { 0 };
        self.calm = if total < limit - 25.0 { self.calm + 1 } else { 0 };
        for p in &l.procs {
            let (key, used) = (p.key(), self.used.contains(&p.key()));
            let Some(k) = self.who.get_mut(&key) else { continue };
            k.hot = if k.cpu >= share { k.hot + 1 } else { 0 };
            if let Some(at) = k.held {
                if used || self.calm >= 4 && l.at - at >= 20.0 {
                    k.held = None;
                    out.free.push(key);
                }
            } else if self.tight >= 2 && k.hot >= 3 && !used && !k.locked && !untouchable(p, keep) {
                k.held = Some(l.at);
                out.hold.push((key, p.name.clone(), k.cpu));
            }
        }
        out
    }

    /// Who is in use.
    fn see(&mut self, l: &Look, front: u32) {
        let by: HashMap<u32, &Seen> = l.procs.iter().map(|p| (p.pid, p)).collect();
        if let Some(p) = by.get(&front) {
            self.front.insert(p.name.to_lowercase(), l.at);
        }
        self.front.retain(|_, at| l.at - *at < RECENT);
        let me = std::process::id();
        self.used = l.procs.iter().filter(|p| {
            if self.front.contains_key(&p.name.to_lowercase()) {
                return true;
            }
            // what the one in front started works for it, and what DarkHub started is work that was asked for
            let mut at = *p;
            for _ in 0..32 {
                if at.pid == front || at.pid == me {
                    return true;
                }
                match by.get(&at.parent) {
                    // the number of a parent that ended may belong to a newer program
                    Some(up) if up.start <= at.start && up.pid != at.pid && !memory::critical(&up.name) => at = up,
                    _ => return false,
                }
            }
            false
        }).map(Seen::key).collect();
    }

    /// It could not be changed: do not ask again.
    pub fn locked(&mut self, k: Key) {
        if let Some(t) = self.who.get_mut(&k) {
            (t.locked, t.held) = (true, None);
        }
    }
    /// Its memory came right back.
    pub fn rest(&mut self, k: Key, until: f64) {
        if let Some(t) = self.who.get_mut(&k) {
            t.rest = until;
        }
    }
    /// Everybody has its priority back.
    pub fn let_go(&mut self) {
        self.who.values_mut().for_each(|t| t.held = None);
    }

    /// Whose memory can go, until `goal` bytes: first who does nothing, the largest first; then, if that is not enough, the
    /// rest in the background. Never what is in use.
    pub fn spare(&self, l: &Look, min: u64, goal: u64, keep: &HashSet<String>) -> Vec<(Key, u64)> {
        let still = |k: &Track| l.at - k.quiet >= STILL;
        let mut all: Vec<(&Seen, &Track)> = l.procs.iter().filter(|p| p.set >= min && !self.used.contains(&p.key()) && !untouchable(p, keep)).filter_map(|p| Some((p, self.who.get(&p.key())?))).filter(|x| x.1.rest <= l.at).collect();
        all.sort_by_key(|(p, k)| (!still(k), std::cmp::Reverse(p.own)));
        let mut sum = 0;
        all.into_iter().take_while(|(p, _)| {
            let more = sum < goal;
            sum += p.own;
            more
        }).map(|(p, _)| (p.key(), p.set)).collect()
    }

    /// The programs that weigh the most, without the parts of Windows.
    pub fn heavy(&self, l: &Look, held: &HashSet<Key>, ram: u64, many: usize) -> Vec<Heavy> {
        let mut by: HashMap<String, Heavy> = HashMap::new();
        for p in l.procs.iter().filter(|p| !p.name.is_empty() && !memory::critical(&p.name) && !p.name.to_lowercase().starts_with("darkhub")) {
            let Some(k) = self.who.get(&p.key()) else { continue };
            let state = match () {
                () if held.contains(&p.key()) => State::Held,
                () if self.used.contains(&p.key()) => State::InUse,
                () if l.at - k.quiet >= STILL => State::Still((l.at - k.quiet) as u32),
                () => State::Working,
            };
            let h = by.entry(p.name.to_lowercase()).or_insert_with(|| Heavy { name: p.name.clone(), count: 0, cpu: 0.0, mem: 0, state });
            h.count += 1;
            h.cpu += k.cpu;
            h.mem += p.own;
            // one that works says more than nine that do not
            h.state = match (h.state, state) {
                (State::Held, _) | (_, State::Held) => State::Held,
                (State::InUse, _) | (_, State::InUse) => State::InUse,
                (State::Still(a), State::Still(b)) => State::Still(a.min(b)),
                _ => State::Working,
            };
        }
        let mut l: Vec<Heavy> = by.into_values().collect();
        let weight = |h: &Heavy| h.cpu + (h.mem as f64 / ram.max(1) as f64 * 100.0) as f32;
        l.sort_by(|a, b| weight(b).total_cmp(&weight(a)).then_with(|| a.name.cmp(&b.name)));
        l.truncate(many);
        l
    }
}

fn untouchable(p: &Seen, keep: &HashSet<String>) -> bool {
    p.pid <= 4 || p.name.is_empty() || memory::critical(&p.name) || delicate(&p.name) || keep.contains(&p.name.to_lowercase())
}

/// Half an hour in which it only grew, and by a lot. Said once: the count begins again.
fn growing(g: &mut VecDeque<(f64, u64)>) -> Option<(u64, u32)> {
    const MINUTES: usize = 30;
    if g.len() <= MINUTES {
        return None;
    }
    let (first, last) = (*g.front()?, *g.back()?);
    // the least of each five minutes is more than before; a program that gives it back is only working
    let least: Vec<u64> = g.make_contiguous().chunks(5).map(|c| c.iter().map(|m| m.1).min().unwrap_or(0)).collect();
    let climbs = least.is_sorted_by(|a, b| a < b);
    // a program that had given a lot back before it began to climb holds less than at first
    let more = last.1.saturating_sub(first.1);
    if climbs && more >= GROWS {
        g.clear();
        return Some((more, ((last.0 - first.0) / 60.0).round() as u32));
    }
    g.pop_front();
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    const GB: u64 = 1 << 30;
    /// It held a lot, gave it back and climbs again, but still holds less than at first.
    #[test]
    fn a_program_that_gave_memory_back_is_not_a_leak() {
        let of = |first: u64, more: u64| (0..31).map(|m| (f64::from(m) * 60.0, if m == 0 { first } else { GB + m as u64 * more })).collect::<VecDeque<_>>();
        assert_eq!(growing(&mut of(10 * GB, 50 << 20)), None);
        assert!(growing(&mut of(GB, 50 << 20)).is_some());
    }
    /// A PC of 4 threads, seen every 2 s: who uses how much of the processor, in %.
    struct Pc {
        l: Look,
        mind: Mind,
        front: memory::Front,
        keep: HashSet<String>,
    }
    impl Pc {
        fn new(names: &[&str]) -> Self {
            let procs = names.iter().enumerate().map(|(i, n)| Seen { pid: 100 + i as u32, start: 5, name: n.to_string(), set: GB, own: GB, ..Default::default() }).collect();
            Self { l: Look { at: 1000.0, idle: 0, procs }, mind: Mind::default(), front: memory::Front { pid: 100, whole: true }, keep: HashSet::new() }
        }
        fn go(&mut self, times: usize, use_: &[f64]) -> Step {
            let mut all = Step::default();
            for _ in 0..times {
                self.l.at += 2.0;
                let full = 2.0 * 1e7 * 4.0;
                self.l.idle += (full * (1.0 - use_.iter().sum::<f64>() / 100.0)) as u64;
                for (p, u) in self.l.procs.iter_mut().zip(use_) {
                    p.time += (full * u / 100.0) as u64;
                }
                let s = self.mind.step(&self.l, self.front, &self.keep, 4);
                all.hold.extend(s.hold);
                all.free.extend(s.free);
                all.leaks.extend(s.leaks);
            }
            all
        }
    }
    #[test]
    fn who_takes_the_processor_from_the_game_is_held_until_it_is_calm() {
        let mut pc = Pc::new(&["game.exe", "render.exe", "Discord.exe", "svchost.exe", "small.exe"]);
        assert!(pc.go(6, &[30.0, 10.0, 5.0, 5.0, 1.0]).hold.is_empty(), "there is room for all");
        let s = pc.go(6, &[40.0, 30.0, 10.0, 10.0, 1.0]);
        assert_eq!(s.hold.iter().map(|h| h.1.as_str()).collect::<Vec<_>>(), ["render.exe"], "not the game, who talks, Windows or who uses little");
        assert!((s.hold[0].2 - 30.0).abs() < 0.1);
        assert!(pc.go(3, &[40.0, 1.0, 0.0, 0.0, 0.0]).free.is_empty(), "it may start again: not at once");
        assert_eq!(pc.go(10, &[20.0, 1.0, 0.0, 0.0, 0.0]).free, [(101, 5)]);
        // a rule of the user protects it
        pc.keep.insert("render.exe".into());
        assert!(pc.go(8, &[50.0, 40.0, 0.0, 0.0, 0.0]).hold.is_empty());
    }
    #[test]
    fn what_comes_to_the_front_is_free_at_once_with_what_it_started() {
        let mut pc = Pc::new(&["game.exe", "terminal.exe", "rustc.exe"]);
        pc.l.procs[2].parent = 101;
        assert_eq!(pc.go(6, &[40.0, 0.0, 50.0]).hold.len(), 1);
        pc.front = memory::Front { pid: 101, whole: false };
        assert_eq!(pc.go(1, &[40.0, 0.0, 50.0]).free, [(102, 5)]);
        assert!(pc.go(8, &[40.0, 0.0, 59.0]).hold.is_empty(), "the game was in front a moment ago: it may be loading");
        // a pid that was used again is not a parent
        pc.front = memory::Front { pid: 100, whole: true };
        pc.l.procs[1].start = 9;
        assert_eq!(pc.go(6, &[40.0, 0.0, 50.0]).hold.len(), 1);
        // a PC that slept says nothing
        pc.l.at += 3600.0;
        pc.mind.let_go();
        assert!(pc.go(1, &[40.0, 0.0, 50.0]).hold.is_empty());
    }
    #[test]
    fn memory_comes_first_from_who_does_nothing() {
        let mut pc = Pc::new(&["game.exe", "busy.exe", "still.exe", "tiny.exe", "explorer.exe"]);
        pc.l.procs[3].set = 1;
        pc.go(40, &[20.0, 5.0, 0.0, 0.0, 0.0]);
        let names = |pc: &Pc, goal| pc.mind.spare(&pc.l, 100 << 20, goal, &pc.keep).iter().map(|k| k.0.0).collect::<Vec<_>>();
        assert_eq!(names(&pc, GB / 2), [102]);
        assert_eq!(names(&pc, 3 * GB), [102, 101], "then the others, never the game, the tiny ones or Windows");
        pc.mind.rest((102, 5), pc.l.at + 60.0);
        assert_eq!(names(&pc, GB / 2), [101], "its memory came right back the last time");
        let h = pc.mind.heavy(&pc.l, &HashSet::new(), 16 * GB, 9);
        assert_eq!(h.iter().map(|h| (h.name.as_str(), h.state)).collect::<Vec<_>>(), [("game.exe", State::InUse), ("busy.exe", State::Working), ("still.exe", State::Still(78)), ("tiny.exe", State::Still(78))]);
    }
    #[test]
    fn who_only_grows_is_said_once() {
        let mut pc = Pc::new(&["game.exe", "leak.exe", "works.exe"]);
        let mut said = vec![];
        for n in 0..(33 * 30) {
            pc.l.procs[1].private += 2 << 20;
            pc.l.procs[2].private = if n % 300 < 200 { n * (4 << 20) } else { 0 };
            said.extend(pc.go(1, &[10.0, 0.0, 0.0]).leaks);
        }
        assert_eq!(said.len(), 1);
        assert!(said[0].0 == "leak.exe" && said[0].1 >= GB && said[0].2 == 30, "{said:?}");
    }
    /// This PC, only read. What it costs is what matters: it runs beside a game.
    #[test]
    fn reads_every_process_cheaply() {
        let (mut room, mut mind) = (vec![], Mind::default());
        let threads = std::thread::available_parallelism().unwrap().get();
        look(&mut room).unwrap();
        let t = Instant::now();
        for _ in 0..10 {
            let l = look(&mut room).unwrap();
            mind.step(&l, memory::front(), &HashSet::new(), threads);
        }
        println!("{:?} each", t.elapsed() / 10);
        let me = std::process::id();
        let end = Instant::now();
        while end.elapsed().as_millis() < 600 {
            std::hint::spin_loop();
        }
        let l = look(&mut room).unwrap();
        mind.step(&l, memory::front(), &HashSet::new(), threads);
        let p = l.procs.iter().find(|p| p.pid == me).unwrap();
        assert!(p.own > 1 << 20 && p.set >= p.own && p.private > 1 << 20 && p.name.to_lowercase().starts_with("dh_system"), "{p:?}");
        assert!(l.procs.len() > 20 && l.procs.iter().any(|p| p.name.eq_ignore_ascii_case("explorer.exe")));
        let mine = mind.who[&p.key()].cpu * threads as f32;
        // the other tests run in this process too, and a busy PC leaves it less than a thread; a mistake with `threads` would show
        assert!((8.0..100.0 * threads as f32 + 1.0).contains(&mine), "about a busy thread: {mine}");
        assert!(mind.cpu.unwrap() > 0.0);
    }
}
