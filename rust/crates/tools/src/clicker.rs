//! Clicks, recorded macros and point lists: the engine, the `.rec` format of TinyTask and the hotkeys.
//! Everything that touches the mouse and the keyboard goes through `Io`, which the tests replace.
use crate::background;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    Move(i32, i32),
    /// 0 left, 1 right, 2 middle.
    Button(u8, bool),
    /// Virtual key, scan code.
    Key(u32, u32, bool),
}

pub trait Io: Send + Sync {
    fn send(&self, a: Act);
    /// Virtual key held now; 1, 2 and 4 are the mouse buttons.
    fn down(&self, vk: u32) -> bool;
    fn cursor(&self) -> (i32, i32);
    /// The pointer is over a window of DarkHub.
    fn over_us(&self) -> bool;
    fn scan(&self, vk: u32) -> u32;
    fn foreground(&self) -> u32;
}

// ---- .rec ----

/// One record: 20 bytes, little-endian, in this order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ev {
    pub kind: u32,
    /// X, or (scan code << 8) | virtual key.
    pub a: u32,
    /// Y, or the scan code.
    pub b: u32,
    pub ms: u32,
    pub hwnd: u32,
}
const MOVE: u32 = 0x200;
const KEY: [u32; 2] = [0x101, 0x100]; // up, down
/// Up and down of left, right and middle.
const BUTTONS: [[u32; 2]; 3] = [[0x202, 0x201], [0x205, 0x204], [0x208, 0x207]];

fn button_of(kind: u32) -> Option<(u8, bool)> {
    BUTTONS.iter().enumerate().find_map(|(i, b)| b.iter().position(|k| *k == kind).map(|d| (i as u8, d == 1)))
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum BadRec {
    /// The size is not a whole number of records, or a record is of an unknown kind.
    Format,
    Empty,
    /// A program that is not TinyTask.
    OtherProgram,
    /// TinyTask itself, without a macro.
    NoMacro,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Rate {
    pub speed: f64,
    /// None: until stopped.
    pub loops: Option<u32>,
}

pub fn encode(events: &[Ev]) -> Vec<u8> {
    let mut out = Vec::with_capacity((events.len() + 3) * 20);
    for e in events {
        [e.kind, e.a, e.b, e.ms, e.hwnd].iter().for_each(|n| out.extend(n.to_le_bytes()));
    }
    out.resize(out.len() + 60, 0); // three empty records end the file
    out
}

const TINY: usize = 36352;
/// Where TinyTask keeps its own size; loops and speed follow at +12 and +20.
fn tiny_anchor(b: &[u8]) -> Option<usize> {
    b.windows(6).position(|w| w == b"36352\0").filter(|a| a + 26 <= b.len())
}

/// Reads a `.rec` or a program compiled by TinyTask, which also says speed and loops.
pub fn decode(b: &[u8]) -> Result<(Vec<Ev>, Option<Rate>), BadRec> {
    let (mut body, mut rate) = (b, None);
    if b.starts_with(b"MZ") {
        let a = tiny_anchor(b).ok_or(BadRec::OtherProgram)?;
        let n = |at: usize| std::str::from_utf8(&b[at..at + 5]).ok().and_then(|s| s.trim().parse::<u32>().ok());
        body = b.get(TINY..).filter(|b| b.len() >= 20).ok_or(BadRec::NoMacro)?;
        rate = Some(Rate {
            speed: match n(a + 20) { None | Some(0) => 1.0, Some(1) => 0.5, Some(s) => f64::from(s.min(100)) },
            loops: match n(a + 12) { Some(n) if n >= 99999 => None, n => Some(n.unwrap_or(1).max(1)) },
        });
    }
    if body.is_empty() || body.len() % 20 != 0 {
        return Err(BadRec::Format);
    }
    let mut out = vec![];
    for r in body.chunks(20) {
        let n = |i: usize| u32::from_le_bytes(r[i * 4..i * 4 + 4].try_into().expect("four bytes"));
        let e = Ev { kind: n(0), a: n(1), b: n(2), ms: n(3), hwnd: n(4) };
        if e.kind == 0 {
            if out.is_empty() { continue } else { break }
        }
        if e.kind != MOVE && !KEY.contains(&e.kind) && button_of(e.kind).is_none() {
            return Err(BadRec::Format);
        }
        out.push(e);
    }
    if out.is_empty() { Err(BadRec::Empty) } else { Ok((out, rate)) }
}

/// TinyTask only knows half speed and whole numbers: 0 is 1x, 1 is 0.5x.
fn tiny_speed(speed: f64) -> u32 {
    if speed < 0.75 { 1 } else if speed < 1.5 { 0 } else { speed.round().min(100.0) as u32 }
}
/// The speed a compiled program really plays at.
pub fn exe_speed(speed: f64) -> f64 {
    match tiny_speed(speed) { 0 => 1.0, 1 => 0.5, n => f64::from(n) }
}

/// A program that plays the macro alone, made from the user's own copy of TinyTask 1.77.
pub fn compile(template: &[u8], events: &[Ev], rate: Rate) -> Result<Vec<u8>, BadRec> {
    let mut out = template.get(..TINY).filter(|b| b.starts_with(b"MZ")).ok_or(BadRec::OtherProgram)?.to_vec();
    let a = tiny_anchor(&out).ok_or(BadRec::OtherProgram)?;
    let speed = tiny_speed(rate.speed);
    out[a + 12..a + 17].copy_from_slice(format!("{:05}", rate.loops.unwrap_or(99999).clamp(1, 99999)).as_bytes());
    out[a + 20..a + 25].copy_from_slice(format!("{speed:05}").as_bytes());
    // the checksum no longer fits; zero means "not given"
    let pe = u32::from_le_bytes(out[0x3c..0x40].try_into().expect("four bytes")) as usize;
    if out.get(pe..pe.saturating_add(4)) == Some(b"PE\0\0") && pe + 0x5c <= out.len() {
        out[pe + 0x58..pe + 0x5c].fill(0);
    }
    out.extend(encode(events));
    Ok(out)
}

// ---- points ----

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Button {
    #[default]
    Left,
    Right,
    Middle,
    Double,
}
impl Button {
    fn index(self) -> u8 {
        match self {
            Self::Right => 1,
            Self::Middle => 2,
            _ => 0,
        }
    }
}

pub const MAX_POINTS: usize = 500;
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Point {
    pub label: String,
    pub enabled: bool,
    pub x: i32,
    pub y: i32,
    pub button: Button,
    pub move_ms: u32,
    pub wait_ms: u32,
    pub hold_ms: u32,
}
impl Default for Point {
    fn default() -> Self {
        Self { label: String::new(), enabled: true, x: 0, y: 0, button: Button::Left, move_ms: 180, wait_ms: 250, hold_ms: 32 }
    }
}
impl Point {
    pub fn fix(&mut self) {
        self.label = self.label.chars().take(48).collect();
        self.x = self.x.clamp(-32768, 32767);
        self.y = self.y.clamp(-32768, 32767);
        self.move_ms = self.move_ms.min(30_000);
        self.wait_ms = self.wait_ms.clamp(10, 600_000);
        self.hold_ms = self.hold_ms.clamp(12, 5_000);
    }
}

/// Moves along a curve like a hand would, a step every 8 ms, or straight.
fn glide(out: &mut Vec<Ev>, from: (i32, i32), to: (i32, i32), ms: u32, dur: u32, bend: f64) {
    let go = |p: (i32, i32), ms| Ev { kind: MOVE, a: p.0 as u32, b: p.1 as u32, ms, hwnd: 0 };
    let (fx, fy, tx, ty) = (f64::from(from.0), f64::from(from.1), f64::from(to.0), f64::from(to.1));
    let dist = (tx - fx).hypot(ty - fy);
    if dur <= 8 || dist < 2.0 {
        return out.push(go(to, ms + dur));
    }
    let arc = (dist * 0.07).min(36.0) * bend / dist;
    let (cx, cy) = ((fx + tx) / 2.0 - (ty - fy) * arc, (fy + ty) / 2.0 + (tx - fx) * arc);
    let steps = (f64::from(dur) / 8.0).round().max(2.0) as u32;
    let mut last = from;
    for s in 1..=steps {
        let t = f64::from(s) / f64::from(steps);
        let e = if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (2.0 - 2.0 * t).powi(3) / 2.0 };
        let at = |a: f64, c: f64, b: f64| ((1.0 - e) * (1.0 - e) * a + 2.0 * (1.0 - e) * e * c + e * e * b).round() as i32;
        let p = if s == steps { to } else { (at(fx, cx, tx), at(fy, cy, ty)) };
        if s == steps || p != last {
            last = p;
            out.push(go(p, ms + (t * f64::from(dur)).round() as u32));
        }
    }
}

/// The enabled points as a macro. The end glides back to the first point, so a repeat does not jump.
pub fn from_points(points: &[Point], curved: bool) -> Vec<Ev> {
    let p: Vec<&Point> = points.iter().filter(|p| p.enabled).collect();
    let (Some(first), mut ms, bend) = (p.first(), 0u32, if curved { 1.0 } else { 0.0 }) else { return vec![] };
    let home = (first.x, first.y);
    let mut out = vec![Ev { kind: MOVE, a: first.x as u32, b: first.y as u32, ms: 0, hwnd: 0 }];
    for (i, q) in p.iter().enumerate() {
        let at = (q.x, q.y);
        if i > 0 {
            glide(&mut out, (p[i - 1].x, p[i - 1].y), at, ms, q.move_ms, if i % 2 == 1 { bend } else { -bend });
            ms += q.move_ms;
        }
        let codes = BUTTONS[q.button.index() as usize];
        for n in 0..if q.button == Button::Double { 2 } else { 1 } {
            ms += n * 45;
            out.push(Ev { kind: codes[1], a: q.x as u32, b: q.y as u32, ms, hwnd: 0 });
            ms += q.hold_ms;
            out.push(Ev { kind: codes[0], a: q.x as u32, b: q.y as u32, ms, hwnd: 0 });
        }
        ms = ms.saturating_add(q.wait_ms); // 500 points of 10 minutes stay far from the limit
        if i + 1 == p.len() {
            let back = p.len() > 1 && first.move_ms > 0;
            glide(&mut out, if back { at } else { home }, home, ms, if back { first.move_ms } else { 0 }, -bend);
        }
    }
    out
}

/// How long `from_points` takes to play, without making it: 500 points may be more than a million moves.
pub fn round_ms(points: &[Point]) -> u64 {
    let on = || points.iter().filter(|p| p.enabled);
    let click = |p: &Point| if p.button == Button::Double { 2 * p.hold_ms + 45 } else { p.hold_ms };
    let moves: u64 = if on().count() > 1 { on().map(|p| u64::from(p.move_ms)).sum() } else { 0 };
    moves + on().map(|p| u64::from(click(p)) + u64::from(p.wait_ms)).sum::<u64>()
}

pub fn length_ms(e: &[Ev]) -> u32 {
    e.last().zip(e.first()).map_or(0, |(b, a)| b.ms.saturating_sub(a.ms))
}

/// What a macro looks like. Of the keys only when: a recording may have a password in it.
#[derive(Default, Debug, PartialEq)]
pub struct Trace {
    pub ms: u32,
    pub keys: usize,
    pub clicks: usize,
    pub moves: usize,
    /// The way of the pointer, in as many steps as can be seen.
    pub path: Vec<(i32, i32)>,
    /// Where it clicked.
    pub spots: Vec<(i32, i32)>,
    /// When keys and buttons were pressed, 0..1 of the length.
    pub key_at: Vec<f32>,
    pub click_at: Vec<f32>,
}
pub fn trace(e: &[Ev]) -> Trace {
    const STEPS: u64 = 600;
    let (ms, from) = (length_ms(e), e.first().map_or(0, |x| x.ms));
    let mut out = Trace { ms, ..Default::default() };
    let mut last = [None; 3];
    for x in e {
        let step = u64::from(x.ms.saturating_sub(from)) * STEPS / u64::from(ms.max(1));
        let at = (x.a as i32, x.b as i32);
        let new = |n: usize, last: &mut [Option<u64>; 3]| last[n].replace(step) != Some(step);
        if x.kind == MOVE {
            out.moves += 1;
            if new(0, &mut last) {
                out.path.push(at);
            }
        } else if x.kind == KEY[1] {
            out.keys += 1;
            if new(1, &mut last) {
                out.key_at.push(step as f32 / STEPS as f32);
            }
        } else if button_of(x.kind).is_some_and(|b| b.1) {
            out.clicks += 1;
            if new(2, &mut last) {
                out.click_at.push(step as f32 / STEPS as f32);
                out.spots.push(at);
                out.path.push(at);
            }
        }
    }
    out
}

// ---- hotkeys ----

/// The last two are the keys that only the Brazilian keyboard has, `/` and the point of its number pad.
const NAMED: [(&str, u32); 49] = [
    ("Mouse4", 5), ("Mouse5", 6), ("MouseMiddle", 4), ("Space", 0x20), ("Tab", 9), ("Enter", 0x0d), ("Backspace", 8), ("Insert", 0x2d), ("Delete", 0x2e), ("Home", 0x24), ("End", 0x23),
    ("PageUp", 0x21), ("PageDown", 0x22), ("Up", 0x26), ("Down", 0x28), ("Left", 0x25), ("Right", 0x27), ("CapsLock", 0x14), ("ScrollLock", 0x91), ("Pause", 0x13), ("PrintScreen", 0x2c),
    ("NumAdd", 0x6b), ("NumSub", 0x6d), ("NumMult", 0x6a), ("NumDiv", 0x6f), ("NumDec", 0x6e),
    ("Num0", 0x60), ("Num1", 0x61), ("Num2", 0x62), ("Num3", 0x63), ("Num4", 0x64), ("Num5", 0x65), ("Num6", 0x66), ("Num7", 0x67), ("Num8", 0x68), ("Num9", 0x69),
    ("-", 0xbd), ("=", 0xbb), (",", 0xbc), (".", 0xbe), ("/", 0xbf), (";", 0xba), ("'", 0xde), ("[", 0xdb), ("]", 0xdd), ("\\", 0xdc), ("`", 0xc0), ("Abnt/", 0xc1), ("Num.", 0xc2),
];
/// Name and the virtual keys that count as it.
const MODS: [(&str, [u32; 2]); 4] = [("Ctrl", [0x11, 0x11]), ("Alt", [0x12, 0x12]), ("Shift", [0x10, 0x10]), ("Win", [0x5b, 0x5c])];

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Hotkey {
    /// One bit per item of `MODS`.
    mods: u8,
    vk: u32,
}
impl Hotkey {
    /// A key that can be a hotkey. Esc stays free: it cancels.
    fn key_name(vk: u32) -> Option<String> {
        match vk {
            0x30..=0x39 | 0x41..=0x5a => Some((vk as u8 as char).to_string()),
            0x70..=0x87 => Some(format!("F{}", vk - 0x6f)),
            _ => NAMED.iter().find(|n| n.1 == vk).map(|n| n.0.to_string()),
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        let mut mods = 0;
        let mut rest = s.trim();
        while let Some((i, m)) = MODS.iter().enumerate().find_map(|(i, m)| {
            let (name, more) = rest.split_at_checked(m.0.len())?;
            Some((i, more.strip_prefix('+').filter(|_| name.eq_ignore_ascii_case(m.0))?))
        }) {
            mods |= 1 << i;
            rest = m;
        }
        let rest = if rest == "+" { "=" } else { rest };
        let vk = (1..256).find(|vk| Self::key_name(*vk).is_some_and(|n| n.eq_ignore_ascii_case(rest)))?;
        Some(Self { mods, vk })
    }
    pub fn name(self) -> String {
        let mut s: String = MODS.iter().enumerate().filter(|(i, _)| self.mods >> i & 1 == 1).map(|(_, m)| format!("{}+", m.0)).collect();
        s += &Self::key_name(self.vk).unwrap_or_default();
        s
    }
    /// Pause and Scroll Lock stop everything: as a hotkey they would start and stop at once.
    pub fn stops(self) -> bool {
        matches!(self.vk, 0x13 | 0x91)
    }
    pub fn bare(self) -> bool {
        self.mods == 0
    }
}
fn mods_down(io: &dyn Io) -> u8 {
    MODS.iter().enumerate().filter(|(_, m)| m.1.iter().any(|k| io.down(*k))).map(|(i, _)| 1 << i).sum()
}

/// Tells each press of the hotkeys once.
#[derive(Default)]
pub struct Watch(pub [bool; 3]);
impl Watch {
    pub fn pressed(&mut self, keys: &[Option<Hotkey>; 3], io: &dyn Io) -> Option<usize> {
        let mods = mods_down(io);
        let mut hit = None;
        for (i, k) in keys.iter().enumerate() {
            let on = k.is_some_and(|k| k.mods == mods && io.down(k.vk));
            if on && !self.0[i] {
                hit = Some(i);
            }
            // a modifier released first is not a new press when it comes back
            self.0[i] = on || self.0[i] && k.is_some_and(|k| io.down(k.vk));
        }
        hit
    }
}

/// Learns a new hotkey: `Some(None)` when Esc gave up.
#[derive(Default)]
pub struct Capture {
    /// What was already held (the click on the button) is not the answer.
    clear: bool,
}
impl Capture {
    pub fn next(&mut self, io: &dyn Io) -> Option<Option<Hotkey>> {
        let vk = (1..256).find(|vk| (Hotkey::key_name(*vk).is_some() || *vk == 0x1b) && io.down(*vk));
        if !self.clear {
            self.clear = vk.is_none();
            return None;
        }
        vk.map(|vk| (vk != 0x1b).then(|| Hotkey { mods: mods_down(io), vk }))
    }
}

// ---- engine ----

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Click,
    Record,
    Play,
    /// The same two, for the clicks in one window.
    Steps,
    Window,
}

struct Run {
    mode: Mode,
    since: Instant,
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

pub struct Engine {
    pub io: Arc<dyn Io>,
    run: Mutex<Option<Run>>,
    /// Clicks sent, or loops played, since the last start.
    pub count: Arc<AtomicU64>,
    /// Pause or Scroll Lock stopped the last macro.
    pub killed: Arc<AtomicBool>,
    recorded: Arc<Mutex<Option<Vec<Ev>>>>,
}

/// Sends, and lets go of whatever is still held when it ends, however it ends.
struct Hands<'a> {
    io: &'a dyn Io,
    buttons: [bool; 3],
    keys: BTreeSet<(u32, u32)>,
}
impl Hands<'_> {
    fn act(&mut self, a: Act) {
        match a {
            Act::Button(b, d) => self.buttons[b as usize] = d,
            Act::Key(vk, s, true) => _ = self.keys.insert((vk, s)),
            Act::Key(vk, _, false) => self.keys.retain(|k| k.0 != vk),
            Act::Move(..) => {}
        }
        self.io.send(a);
    }
    fn release(&mut self) {
        for b in 0..3 {
            if self.buttons[b as usize] {
                self.act(Act::Button(b, false));
            }
        }
        for (vk, s) in std::mem::take(&mut self.keys) {
            self.io.send(Act::Key(vk, s, false));
        }
    }
}
impl Drop for Hands<'_> {
    fn drop(&mut self) {
        self.release();
    }
}

/// Sleeps until `t`; false when it must stop. Rust sleeps on Windows' high-resolution timer.
pub fn wait(t: Instant, go_on: &dyn Fn() -> bool) -> bool {
    loop {
        if !go_on() {
            return false;
        }
        match t.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()) {
            Some(d) => std::thread::sleep(d.min(Duration::from_millis(10))),
            None => return true,
        }
    }
}

/// The hotkey that started it is still held, and its Ctrl or Shift would change what every click and key does. A second at most.
fn let_go(io: &dyn Io, go_on: &dyn Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(1);
    while mods_down(io) != 0 && Instant::now() < end && go_on() {
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn click(io: &dyn Io, button: Button, every: Duration, on_us: bool, go_on: &dyn Fn() -> bool, count: &AtomicU64) {
    let mut h = Hands { io, buttons: [false; 3], keys: BTreeSet::new() };
    let hold = (every / 3).clamp(Duration::from_micros(333), Duration::from_millis(12));
    let mut next = Instant::now();
    while go_on() {
        // over DarkHub the clicks wait: the first one would press "Stop"
        if on_us || !io.over_us() {
            for n in 0..if button == Button::Double { 2 } else { 1 } {
                if n > 0 && !wait(Instant::now() + Duration::from_millis(20), go_on) {
                    return;
                }
                h.act(Act::Button(button.index(), true));
                std::thread::sleep(hold);
                h.act(Act::Button(button.index(), false));
                count.fetch_add(1, Relaxed);
            }
        }
        // counted from the plan, not from now: small delays do not add up
        next = (next + every).max(Instant::now());
        wait(next, go_on);
    }
}

fn play(io: &dyn Io, ev: &[Ev], r: Rate, go_on: &dyn Fn() -> bool, count: &AtomicU64) {
    let mut h = Hands { io, buttons: [false; 3], keys: BTreeSet::new() };
    let Some(base) = ev.first().map(|e| e.ms) else { return };
    let ms = Duration::from_millis(1);
    let mut n = 0;
    while r.loops.is_none_or(|l| n < l) {
        let t0 = Instant::now();
        let due = |e: &Ev| t0 + Duration::from_secs_f64(f64::from(e.ms.saturating_sub(base)) / 1000.0 / r.speed.clamp(0.1, 100.0));
        let mut free = t0; // presses stay 1 ms apart, or fast speeds would be too fast to notice
        for (i, e) in ev.iter().enumerate() {
            let moving = e.kind == MOVE;
            if moving && !h.buttons.contains(&true) && ev.get(i + 1).is_some_and(|x| x.kind == MOVE && due(x) <= Instant::now()) {
                continue; // late: the next position is already due
            }
            if !wait(if moving { due(e) } else { due(e).max(free) }, go_on) {
                return;
            }
            if moving {
                h.act(Act::Move(e.a as i32, e.b as i32));
            } else if let Some((b, d)) = button_of(e.kind) {
                h.act(Act::Move(e.a as i32, e.b as i32));
                h.act(Act::Button(b, d));
            } else if !matches!(e.a & 0xff, 0 | 0x13 | 0x91 | 0xa0) {
                h.act(Act::Key(e.a & 0xff, e.b & 0xff, e.kind == KEY[1])); // Pause and Scroll Lock would stop the macro itself
            }
            if !moving {
                free = Instant::now() + ms;
            }
        }
        h.release();
        n += 1;
        count.fetch_add(1, Relaxed);
        if !wait(t0 + ms, go_on) {
            return;
        }
    }
}

/// Pause or Scroll Lock was pressed: everything stops, from any program.
fn panic_key(io: &dyn Io, killed: &AtomicBool) -> bool {
    if io.down(0x13) || io.down(0x91) {
        killed.store(true, Relaxed);
    }
    killed.load(Relaxed)
}

/// Builds a macro from what the mouse and the keyboard do.
struct Recorder {
    held: [bool; 256],
    at: (i32, i32),
    skip: Vec<Hotkey>,
    out: Vec<Ev>,
}
impl Recorder {
    fn new(io: &dyn Io, skip: Vec<Hotkey>) -> Self {
        let at = io.cursor();
        let first = Ev { kind: MOVE, a: at.0 as u32, b: at.1 as u32, ms: 0, hwnd: io.foreground() };
        Self { held: std::array::from_fn(|k| io.down(k as u32)), at, skip, out: vec![first] }
    }
    fn tick(&mut self, ms: u32, io: &dyn Io) {
        // what happens over DarkHub (the click on "Stop") is not part of the macro
        let us = io.over_us();
        let (at, hwnd) = (io.cursor(), io.foreground());
        if at != self.at && !us {
            self.at = at;
            self.out.push(Ev { kind: MOVE, a: at.0 as u32, b: at.1 as u32, ms, hwnd });
        }
        let mods = mods_down(io);
        for vk in (1..256u32).filter(|k| matches!(k, 1 | 2 | 4 | 8..) && !(0xa0..=0xa5).contains(k)) {
            let d = io.down(vk);
            // a hotkey stays out; its key alone, or with others, is typing. `finish` drops the release
            if d == std::mem::replace(&mut self.held[vk as usize], d) || d && self.skip.iter().any(|h| (h.vk, h.mods) == (vk, mods)) {
                continue;
            }
            let e = match vk {
                1 | 2 | 4 if us => continue,
                1 | 2 | 4 => Ev { kind: BUTTONS[[0, 0, 1, 0, 2][vk as usize]][usize::from(d)], a: at.0 as u32, b: at.1 as u32, ms, hwnd },
                _ => { let s = io.scan(vk) & 0xff; Ev { kind: KEY[usize::from(d)], a: s << 8 | vk, b: s, ms, hwnd } }
            };
            self.out.push(e);
        }
    }
    /// Without halves: a release whose press came before, or a press never released (the hotkey that stopped it).
    fn finish(self) -> Vec<Ev> {
        let key = |e: &Ev| if let Some((b, d)) = button_of(e.kind) { Some((u32::from(b) + 1000, d)) } else if e.kind == MOVE { None } else { Some((e.a & 0xff, e.kind == KEY[1])) };
        let mut open = std::collections::HashMap::new();
        let mut keep = vec![true; self.out.len()];
        for (i, e) in self.out.iter().enumerate() {
            match key(e) {
                Some((k, true)) => _ = open.insert(k, i),
                Some((k, false)) => keep[i] = open.remove(&k).is_some(),
                None => {}
            }
        }
        open.values().for_each(|i| keep[*i] = false);
        self.out.into_iter().zip(keep).filter(|x| x.1).map(|x| x.0).collect()
    }
}

impl Engine {
    pub fn new(io: Arc<dyn Io>) -> Self {
        Self { io, run: Mutex::default(), count: Arc::default(), killed: Arc::default(), recorded: Arc::default() }
    }

    pub fn mode(&self) -> Option<(Mode, Duration)> {
        crate::bridge::lock(&self.run).as_ref().filter(|r| !r.thread.is_finished()).map(|r| (r.mode, r.since.elapsed()))
    }

    /// A recording that reached its limit ended alone, and what it made was not taken yet.
    pub fn full(&self) -> bool {
        crate::bridge::lock(&self.run).as_ref().is_some_and(|r| r.mode == Mode::Record && r.thread.is_finished())
    }
    /// Ends what is running and waits for it to let go of the keys.
    pub fn stop(&self) {
        let run = crate::bridge::lock(&self.run).take(); // the page asks for the mode while this waits
        if let Some(r) = run {
            r.stop.store(true, Relaxed);
            let _ = r.thread.join();
        }
    }

    fn begin(&self, mode: Mode, work: impl FnOnce(&dyn Io, &AtomicBool) + Send + 'static) {
        self.stop();
        self.count.store(0, Relaxed);
        self.killed.store(false, Relaxed);
        let (stop, io) = (Arc::new(AtomicBool::new(false)), self.io.clone());
        let s = stop.clone();
        let thread = std::thread::spawn(move || work(&*io, &s));
        // the page and a hotkey at the same time: the one that lost the race would go on with nobody to stop it
        if let Some(r) = crate::bridge::lock(&self.run).replace(Run { mode, since: Instant::now(), stop, thread }) {
            r.stop.store(true, Relaxed);
        }
    }

    /// `limit`: the test over DarkHub's own area, which ends alone.
    pub fn click(&self, button: Button, every_ms: u32, limit: Option<Duration>) {
        let (count, killed) = (self.count.clone(), self.killed.clone());
        let end = limit.map(|l| Instant::now() + l);
        self.begin(Mode::Click, move |io, stop| {
            let go_on = || !stop.load(Relaxed) && !panic_key(io, &killed) && end.is_none_or(|e| Instant::now() < e && io.over_us());
            let_go(io, &go_on);
            click(io, button, Duration::from_millis(u64::from(every_ms.clamp(1, 10_000))), end.is_some(), &go_on, &count);
        });
    }

    pub fn play(&self, ev: impl Into<Arc<Vec<Ev>>>, r: Rate) {
        let ev = ev.into();
        self.play_made(move || ev, r);
    }
    /// The same with a macro that is made on the thread that plays it: a long list of points may be more than a million moves.
    pub fn play_made(&self, make: impl FnOnce() -> Arc<Vec<Ev>> + Send + 'static, r: Rate) {
        let (count, killed) = (self.count.clone(), self.killed.clone());
        self.begin(Mode::Play, move |io, stop| {
            let go_on = || !stop.load(Relaxed) && !panic_key(io, &killed);
            let ev = make();
            let_go(io, &go_on);
            play(io, &ev, r, &go_on, &count);
        });
    }

    /// `skip`: the hotkeys, which are not part of the macro.
    pub fn record(&self, skip: Vec<Hotkey>) {
        let out = self.recorded.clone();
        let count = self.count.clone();
        self.begin(Mode::Record, move |io, stop| {
            let mut r = Recorder::new(io, skip);
            let t0 = Instant::now();
            while !stop.load(Relaxed) && r.out.len() < 2_000_000 {
                std::thread::sleep(Duration::from_millis(4));
                r.tick(t0.elapsed().as_millis() as u32, io);
                count.store(r.out.len() as u64, Relaxed);
            }
            *crate::bridge::lock(&out) = Some(r.finish());
        });
    }

    /// The steps of one window, behind the others or not.
    pub fn window(&self, main: background::Win, s: background::Script, only: Option<usize>, live: Arc<background::Live>) {
        let (count, killed) = (self.count.clone(), self.killed.clone());
        self.begin(Mode::Window, move |io, stop| {
            let go_on = || !stop.load(Relaxed) && !panic_key(io, &killed);
            background::play(io, main, &s, only, &live, &count, stop, &go_on);
        });
    }
    /// Each click of the person in that program, as it happens.
    pub fn steps(&self, main: background::Win, out: Arc<Mutex<Vec<Option<background::Step>>>>) {
        let (count, killed) = (self.count.clone(), self.killed.clone());
        self.begin(Mode::Steps, move |io, stop| {
            let mut r = background::Recorder::new(main, io);
            while !stop.load(Relaxed) && !panic_key(io, &killed) && background::open(main) {
                std::thread::sleep(Duration::from_millis(4));
                r.tick(io, |s| {
                    count.fetch_add(u64::from(s.is_some()), Relaxed);
                    crate::bridge::lock(&out).push(s);
                });
            }
        });
    }

    /// What the last recording made, once.
    pub fn take_recorded(&self) -> Option<Vec<Ev>> {
        crate::bridge::lock(&self.recorded).take()
    }
}
impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
    }
}

// ---- Windows ----

/// On a mouse set for the left hand Windows swaps what it is sent, and tells the buttons as they are on the mouse. Here "left"
/// is always the one that clicks, as in the files of TinyTask. Middle and the others stay.
fn swapped(button: u32, first: u32, swap: bool) -> u32 {
    if swap && (first..first + 2).contains(&button) { 2 * first + 1 - button } else { button }
}
fn left_handed() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON};
    // SAFETY: no pointers.
    unsafe { GetSystemMetrics(SM_SWAPBUTTON) != 0 }
}

pub struct Win;
impl Io for Win {
    fn send(&self, a: Act) {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        use windows::Win32::UI::WindowsAndMessaging::*;
        let mouse = |f: MOUSE_EVENT_FLAGS, x: i32, y: i32| INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: x, dy: y, dwFlags: f, ..Default::default() } } };
        let input = match a {
            Act::Move(x, y) => {
                // SAFETY: no pointers.
                let [l, t, w, h] = unsafe { [SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN].map(|m| GetSystemMetrics(m)) };
                let n = |v: i32, o: i32, s: i32| (i64::from(v - o) * 65535 / i64::from((s - 1).max(1))) as i32;
                // the scaled position can be a pixel off, so it is also set exactly
                // SAFETY: no pointers.
                let _ = unsafe { SetCursorPos(x, y) };
                mouse(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, n(x, l, w), n(y, t, h))
            }
            Act::Button(b, d) => mouse([[MOUSEEVENTF_LEFTUP, MOUSEEVENTF_LEFTDOWN], [MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_RIGHTDOWN], [MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MIDDLEDOWN]][swapped(b as u32, 0, left_handed()) as usize][usize::from(d)], 0, 0),
            Act::Key(vk, scan, d) => {
                let mut f = if d { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_KEYUP };
                if matches!(vk, 0x21..=0x2e | 0x5b..=0x5d | 0xa3 | 0xa5 | 0x6f) {
                    f |= KEYEVENTF_EXTENDEDKEY;
                }
                INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk as u16), wScan: scan as u16, dwFlags: f, ..Default::default() } } }
            }
        };
        // SAFETY: one complete INPUT with its size.
        unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
    }
    fn down(&self, vk: u32) -> bool {
        let vk = if vk < 3 { swapped(vk, 1, left_handed()) } else { vk };
        // SAFETY: no pointers.
        unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(vk as i32) < 0 }
    }
    fn cursor(&self) -> (i32, i32) {
        let mut p = windows::Win32::Foundation::POINT::default();
        // SAFETY: writes to a local.
        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p) };
        (p.x, p.y)
    }
    fn over_us(&self) -> bool {
        use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, WindowFromPoint};
        let (x, y) = self.cursor();
        let mut pid = 0;
        // SAFETY: writes to a local.
        unsafe { GetWindowThreadProcessId(WindowFromPoint(windows::Win32::Foundation::POINT { x, y }), Some(&mut pid)) };
        pid == std::process::id()
    }
    fn scan(&self, vk: u32) -> u32 {
        use windows::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_VSC, MapVirtualKeyW};
        // SAFETY: no pointers.
        unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_VSC) }
    }
    fn foreground(&self) -> u32 {
        // SAFETY: no arguments.
        unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }.0 as usize as u32
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Nothing reaches the PC: it writes down what would be sent.
    #[derive(Default)]
    pub struct Fake {
        pub sent: Mutex<Vec<(Instant, Act)>>,
        pub held: Mutex<BTreeSet<u32>>,
        pub at: Mutex<(i32, i32)>,
        pub us: AtomicBool,
    }
    impl Io for Fake {
        fn send(&self, a: Act) { self.sent.lock().unwrap().push((Instant::now(), a)) }
        fn down(&self, vk: u32) -> bool { self.held.lock().unwrap().contains(&vk) }
        fn cursor(&self) -> (i32, i32) { *self.at.lock().unwrap() }
        fn over_us(&self) -> bool { self.us.load(Relaxed) }
        fn scan(&self, vk: u32) -> u32 { vk + 1 }
        fn foreground(&self) -> u32 { 7 }
    }
    impl Fake {
        fn acts(&self) -> Vec<Act> { self.sent.lock().unwrap().iter().map(|x| x.1).collect() }
        pub fn hold(&self, k: &[u32]) { *self.held.lock().unwrap() = k.iter().copied().collect() }
    }
    fn ev(kind: u32, a: u32, b: u32, ms: u32) -> Ev { Ev { kind, a, b, ms, hwnd: 0 } }
    fn until(what: &str, f: impl Fn() -> bool) {
        let t = Instant::now();
        while !f() {
            assert!(t.elapsed() < Duration::from_secs(5), "{what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn a_recording_that_ended_alone_is_still_taken() {
        let e = Engine::new(Arc::new(Fake::default()));
        *e.run.lock().unwrap() = Some(Run { mode: Mode::Record, since: Instant::now(), stop: Arc::default(), thread: std::thread::spawn(|| {}) });
        until("ended", || e.full());
        assert!(e.mode().is_none());
        e.stop();
        assert!(!e.full());
    }
    #[test]
    fn rec_files() {
        let e = vec![ev(MOVE, -5i32 as u32, 7, 0), ev(0x201, 1, 2, 10), ev(0x202, 1, 2, 20), ev(0x100, 0x1e41, 0x1e, 30), ev(0x101, 0x1e41, 0x1e, 40)];
        let b = encode(&e);
        assert_eq!((b.len(), decode(&b).unwrap()), (160, (e.clone(), None)));
        assert_eq!(decode(&[&[0; 20][..], &b].concat()).unwrap().0, e); // empty records at the start
        assert_eq!(decode(&b[..30]), Err(BadRec::Format));
        assert_eq!(decode(&[0; 60]), Err(BadRec::Empty));
        assert_eq!(decode(&[9; 20]), Err(BadRec::Format));
        assert_eq!(decode(b"MZ but not TinyTask"), Err(BadRec::OtherProgram));
        // a stand-in with the same layout as TinyTask 1.77
        let mut exe = vec![0u8; TINY];
        exe[..2].copy_from_slice(b"MZ");
        exe[0x3c] = 0x80;
        exe[0x80..0x84].copy_from_slice(b"PE\0\0");
        exe[0x80 + 0x58] = 9;
        exe[1000..1006].copy_from_slice(b"36352\0");
        assert_eq!(decode(&exe), Err(BadRec::NoMacro));
        for r in [Rate { speed: 1.0, loops: Some(3) }, Rate { speed: 0.5, loops: None }, Rate { speed: 100.0, loops: Some(1) }] {
            let out = compile(&exe, &e, r).unwrap();
            assert_eq!((decode(&out).unwrap(), out[0x80 + 0x58]), ((e.clone(), Some(r)), 0));
        }
        for (asked, plays) in [(0.25, 0.5), (0.7, 0.5), (1.0, 1.0), (1.4, 1.0), (1.5, 2.0), (8.0, 8.0)] {
            let r = Rate { speed: asked, loops: Some(1) };
            assert_eq!((exe_speed(asked), decode(&compile(&exe, &e, r).unwrap()).unwrap().1.unwrap().speed), (plays, plays));
        }
        assert_eq!(compile(b"MZ", &e, Rate { speed: 1.0, loops: None }), Err(BadRec::OtherProgram));
    }
    #[test]
    fn points_become_a_loop() {
        let p = |x, y| Point { x, y, ..Default::default() };
        let mut v = vec![p(0, 0), p(-300, 400), p(9, 9)];
        v[2].enabled = false;
        let e = from_points(&v, true);
        assert!(e.windows(2).all(|w| w[0].ms <= w[1].ms));
        assert_eq!((e.last().unwrap().a, e.last().unwrap().b, length_ms(&e)), (0, 0, (32 + 250 + 180) * 2));
        assert!(e.iter().filter(|e| e.kind == MOVE).count() > 30 && e.iter().any(|e| e.a as i32 == -300 && e.kind == 0x201));
        // straight when asked: every step stays on the line
        assert!(from_points(&v, false).iter().all(|e| (f64::from(e.a as i32) * 4.0 / 3.0 + f64::from(e.b as i32)).abs() < 1.5));
        assert_eq!(from_points(&[Point { button: Button::Double, ..p(1, 1) }], true).iter().filter(|e| e.kind == 0x201).count(), 2);
        assert!(from_points(&[], true).is_empty());
        let mixed = [p(0, 0), Point { button: Button::Double, hold_ms: 20, ..p(9, 9) }, Point { enabled: false, ..p(5, 5) }, Point { move_ms: 0, wait_ms: 900, ..p(50, 9) }];
        for v in [&mixed[..], &mixed[..1], &v[..], &[]] {
            assert_eq!(round_ms(v), u64::from(length_ms(&from_points(v, true))));
        }
    }
    #[test]
    fn a_macro_is_drawn_without_its_keys() {
        let e = vec![ev(MOVE, 10, 20, 100), ev(0x100, 0x1e41, 0x1e, 200), ev(0x101, 0x1e41, 0x1e, 250), ev(MOVE, -5i32 as u32, 9, 600), ev(0x201, -5i32 as u32, 9, 700), ev(0x202, -5i32 as u32, 9, 1100)];
        let t = trace(&e);
        assert_eq!((t.ms, t.keys, t.clicks, t.moves), (1000, 1, 1, 2));
        assert_eq!((t.path, t.spots, t.key_at, t.click_at), (vec![(10, 20), (-5, 9), (-5, 9)], vec![(-5, 9)], vec![0.1], vec![0.6]));
        // as many steps as can be seen, however long it is
        let long: Vec<Ev> = (0..100_000).map(|i| ev(MOVE, i, i, i)).collect();
        assert!((500..=601).contains(&trace(&long).path.len()));
        assert_eq!(trace(&[]), Trace::default());
    }
    #[test]
    fn hotkey_names() {
        for (s, want) in [("ctrl+shift+f6", "Ctrl+Shift+F6"), ("Shift+Ctrl+a", "Ctrl+Shift+A"), ("Ctrl++", "Ctrl+="), ("Mouse4", "Mouse4"), ("Alt+Num0", "Alt+Num0"), ("Win+\\", "Win+\\"), ("F24", "F24"), ("Ctrl+Abnt/", "Ctrl+Abnt/"), ("Num.", "Num.")] {
            assert_eq!(Hotkey::parse(s).unwrap().name(), want);
        }
        for s in ["", "Ctrl", "Ctrl+", "Escape", "F25", "Ctrl+é", "Ctrl+Foo", "é"] {
            assert!(Hotkey::parse(s).is_none(), "{s}");
        }
    }
    #[test]
    fn a_press_counts_once_and_only_with_the_same_modifiers() {
        let (io, mut w) = (Fake::default(), Watch::default());
        let k = [Hotkey::parse("Ctrl+Shift+F6"), Hotkey::parse("F6"), None];
        let mut now = |held: &[u32]| { io.hold(held); w.pressed(&k, &io) };
        assert_eq!(now(&[0x11, 0x10]), None);
        assert_eq!(now(&[0x11, 0x10, 0x75]), Some(0));
        assert_eq!(now(&[0x11, 0x10, 0x75]), None);
        assert_eq!(now(&[0x11, 0x75]), None);
        assert_eq!(now(&[]), None);
        assert_eq!(now(&[0x75]), Some(1));
        let mut c = Capture::default();
        let mut next = |held: &[u32]| { io.hold(held); c.next(&io) };
        assert_eq!((next(&[0x0d]), next(&[]), next(&[0x11])), (None, None, None));
        assert_eq!(next(&[0x11, 0x41]).unwrap().unwrap().name(), "Ctrl+A");
        assert_eq!(next(&[0x1b]), Some(None));
    }
    #[test]
    fn clicks_keep_the_pace_and_wait_over_our_window() {
        let io = Arc::new(Fake::default());
        let e = Engine::new(io.clone());
        io.us.store(true, Relaxed);
        e.click(Button::Right, 20, None);
        std::thread::sleep(Duration::from_millis(60));
        assert!(io.acts().is_empty());
        io.us.store(false, Relaxed);
        until("clicks", || e.count.load(Relaxed) >= 10);
        assert_eq!(e.mode().unwrap().0, Mode::Click);
        e.stop();
        assert!(e.mode().is_none());
        let s = io.sent.lock().unwrap();
        assert!(s.len() % 2 == 0 && s.chunks(2).all(|c| c[0].1 == Act::Button(1, true) && c[1].1 == Act::Button(1, false)));
        let span = s[18].0 - s[0].0; // nine intervals
        assert!((Duration::from_millis(170)..Duration::from_millis(400)).contains(&span), "{span:?}");
    }
    #[test]
    fn macros_play_stop_and_let_go() {
        let io = Arc::new(Fake::default());
        let e = Engine::new(io.clone());
        let m = vec![ev(MOVE, 5, 6, 100), ev(0x201, 5, 6, 110), ev(0x202, 5, 6, 120), ev(0x100, 0x1e41, 0x1e, 130), ev(0x100, 0x4513, 0x45, 131)];
        e.play(m.clone(), Rate { speed: 2.0, loops: Some(2) });
        until("the end", || e.mode().is_none());
        let one = [Act::Move(5, 6), Act::Move(5, 6), Act::Button(0, true), Act::Move(5, 6), Act::Button(0, false), Act::Key(0x41, 0x1e, true), Act::Key(0x41, 0x1e, false)];
        assert_eq!((io.acts(), e.count.load(Relaxed)), ([one, one].concat(), 2));
        // the Pause key ends an endless one, with the button released
        io.sent.lock().unwrap().clear();
        e.play(vec![ev(0x201, 1, 1, 0), ev(0x202, 1, 1, 60_000)], Rate { speed: 1.0, loops: None });
        until("the press", || io.acts().len() == 2);
        io.hold(&[0x13]);
        until("the stop", || e.mode().is_none());
        assert!(e.killed.load(Relaxed) && io.acts().last() == Some(&Act::Button(0, false)));
        // and the plain clicker too
        io.hold(&[]);
        io.sent.lock().unwrap().clear();
        e.click(Button::Left, 1, None);
        until("a click", || io.acts().len() >= 2);
        io.hold(&[0x91]);
        until("the clicker's stop", || e.mode().is_none());
        assert!(e.killed.load(Relaxed));
    }
    /// A long list of points is made on the thread of the engine, not on the one of the window, and stopping while it is made plays nothing.
    #[test]
    fn a_macro_made_on_the_way() {
        let io = Arc::new(Fake::default());
        let e = Engine::new(io.clone());
        let slow = |ms| move || { std::thread::sleep(Duration::from_millis(ms)); Arc::new(vec![ev(0x201, 1, 1, 0), ev(0x202, 1, 1, 1)]) };
        let from = Instant::now();
        e.play_made(slow(300), Rate { speed: 1.0, loops: Some(1) });
        assert!(from.elapsed() < Duration::from_millis(200) && e.mode().is_some_and(|m| m.0 == Mode::Play));
        until("the end", || e.mode().is_none());
        assert_eq!(io.acts().last(), Some(&Act::Button(0, false)));
        io.sent.lock().unwrap().clear();
        e.play_made(slow(100), Rate { speed: 1.0, loops: None });
        e.stop();
        until("the stop", || e.mode().is_none());
        std::thread::sleep(Duration::from_millis(150));
        assert!(io.acts().is_empty());
    }
    #[test]
    fn a_left_handed_mouse_still_clicks_with_the_left() {
        assert_eq!([0, 1, 2].map(|b| swapped(b, 0, true)), [1, 0, 2]);
        assert_eq!([1, 2, 4, 5].map(|k| swapped(k, 1, true)), [2, 1, 4, 5]);
        assert_eq!([0, 1, 2].map(|b| swapped(b, 0, false)), [0, 1, 2]);
    }
    #[test]
    fn waits_for_the_keys_of_the_hotkey_to_go_up() {
        let io = Arc::new(Fake::default());
        let e = Engine::new(io.clone());
        for play in [false, true] {
            io.hold(&[0x11, 0x75]);
            if play { e.play(vec![ev(MOVE, 1, 1, 0)], Rate { speed: 1.0, loops: Some(1) }) } else { e.click(Button::Left, 1, None) }
            std::thread::sleep(Duration::from_millis(60));
            assert!(io.acts().is_empty());
            io.hold(&[0x75]);
            until("it starts", || !io.acts().is_empty());
            e.stop();
            io.sent.lock().unwrap().clear();
        }
    }
    #[test]
    fn records_what_happens_outside_darkhub() {
        let io = Fake::default();
        io.hold(&[1]); // the click that started it
        let mut r = Recorder::new(&io, vec![Hotkey::parse("Ctrl+F7").unwrap()]);
        let mut at = |ms, pos, held: &[u32], us| { *io.at.lock().unwrap() = pos; io.hold(held); io.us.store(us, Relaxed); r.tick(ms, &io) };
        at(4, (0, 0), &[], false); // its release
        at(8, (3, 4), &[1], false);
        at(12, (3, 4), &[], false);
        at(16, (3, 4), &[0x41], false);
        at(20, (3, 4), &[], false);
        at(24, (90, 90), &[1], true); // over DarkHub
        at(25, (90, 90), &[0x76], false); // the key of the hotkey, alone: typing
        at(26, (90, 90), &[], false);
        at(28, (90, 90), &[0x11, 0x76], false); // the hotkey that stops
        let e = r.finish();
        let kinds: Vec<_> = e.iter().map(|e| (e.kind, e.ms)).collect();
        assert_eq!(kinds, [(MOVE, 0), (MOVE, 8), (0x201, 8), (0x202, 12), (0x100, 16), (0x101, 20), (MOVE, 25), (0x100, 25), (0x101, 26)]);
        assert_eq!((e[4].a, e[4].b, e[4].hwnd), (0x4241, 0x42, 7));
    }
}
