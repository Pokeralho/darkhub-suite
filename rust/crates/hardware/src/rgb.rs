//! The lights of the motherboard, of the memory, of the coolers and of what is plugged by USB, of every maker. Who talks to
//! them is OpenRGB, a separate program that the person installs with a click; here is the client of its network protocol,
//! which only listens on this PC. OpenRGB runs hidden and only while the page is used: the parts keep the colour by themselves.
use dh_core::{proc, settings, sys};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows::Win32::UI::Shell::{FOLDERID_ProgramData, FOLDERID_ProgramFilesX64, FOLDERID_System, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::core::GUID;

const PORT: u16 = 6742;
/// The newest way to describe a part that DarkHub knows; newer servers answer the old one too.
const SPEAKS: u32 = 3;
const FILE: &str = "rgb";
const NAME: &str = "OpenRGB.exe";

// what an effect takes
const SPEED: u32 = 1;
const BRIGHT: u32 = 1 << 4;
const EACH: u32 = 1 << 5;
const COLOURS: u32 = 1 << 6;
const RANDOM: u32 = 1 << 7;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mode {
    pub name: String,
    value: u32,
    pub flags: u32,
    speed: [u32; 3],
    bright: [u32; 3],
    colours: [u32; 2],
    direction: u32,
    colour_mode: u32,
    own: Vec<u32>,
}
impl Mode {
    pub fn has_speed(&self) -> bool {
        self.flags & SPEED != 0 && self.speed[0] != self.speed[1]
    }
    pub fn has_bright(&self) -> bool {
        self.flags & BRIGHT != 0 && self.bright[0] != self.bright[1]
    }
    pub fn has_colour(&self) -> bool {
        self.flags & (EACH | COLOURS) != 0
    }
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Zone {
    pub name: String,
    pub least: u32,
    pub most: u32,
    pub leds: u32,
}
impl Zone {
    /// A header where a strip is plugged in: only the person knows how many LEDs it has.
    pub fn open(&self) -> bool {
        self.least != self.most
    }
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    /// The same every time that DarkHub opens, for the saved looks.
    pub key: String,
    pub kind: u32,
    pub name: String,
    pub vendor: String,
    pub modes: Vec<Mode>,
    pub active: usize,
    pub zones: Vec<Zone>,
    pub leds: usize,
}

// ---------------------------------------------------------------- what the person chooses

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Effect {
    #[default]
    Still,
    Off,
    /// By its name on that part.
    Named(String),
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub effect: Effect,
    pub colour: [u8; 3],
    /// Percent.
    pub bright: u8,
    pub speed: u8,
}
impl Default for Look {
    fn default() -> Self {
        Self { effect: Effect::Still, colour: [255, 30, 45], bright: 100, speed: 50 }
    }
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    /// Parts that forget the colour without power get it back when DarkHub opens.
    pub at_start: bool,
    pub looks: BTreeMap<String, Look>,
}
pub fn load() -> Saved {
    settings::load(FILE)
}
pub fn save(s: &Saved) {
    settings::save_later(FILE, s);
}

/// "Breathing" of one maker is "Breath" of another: the effects that almost every part has.
pub fn common(d: &Device, words: &[&str]) -> Option<String> {
    words.iter().find_map(|w| d.modes.iter().find(|m| m.name.eq_ignore_ascii_case(w))).or_else(|| words.iter().find_map(|w| d.modes.iter().find(|m| m.name.to_ascii_lowercase().contains(&w.to_ascii_lowercase())))).map(|m| m.name.clone())
}
pub const BREATHE: [&str; 2] = ["Breathing", "Breath"];
pub const RAINBOW: [&str; 5] = ["Rainbow Wave", "Rainbow", "Spectrum Cycle", "Color Cycle", "Spectrum"];

fn packed([r, g, b]: [u8; 3], percent: u8) -> u32 {
    let p = |c: u8| u32::from(c) * u32::from(percent.min(100)) / 100;
    p(r) | p(g) << 8 | p(b) << 16
}
fn between([least, most]: [u32; 2], percent: u8) -> u32 {
    // some parts count the speed backwards
    let (a, b) = (f64::from(least), f64::from(most));
    (a + (b - a) * f64::from(percent.min(100)) / 100.0).round() as u32
}
/// The effect to turn on and the colour of each LED, if it goes one by one. `None`: this part has nothing like it.
fn plan(d: &Device, l: &Look) -> Option<(usize, Mode, Option<u32>)> {
    let named = |n: &str| d.modes.iter().position(|m| m.name.eq_ignore_ascii_case(n));
    // "Static" stays on the part by itself; "Direct" is for who paints without stopping, and some parts forget it
    let still = || ["Static", "Custom", "Direct"].iter().find_map(|n| named(n).filter(|i| d.modes[*i].has_colour())).or_else(|| d.modes.iter().position(|m| m.flags & EACH != 0)).or_else(|| d.modes.iter().position(|m| m.name.to_ascii_lowercase().contains("static") && m.has_colour()));
    let (i, colour) = match &l.effect {
        Effect::Off => match named("Off") {
            Some(i) => (i, [0; 3]),
            None => (still()?, [0; 3]),
        },
        Effect::Still => (still()?, l.colour),
        Effect::Named(n) => (named(n)?, l.colour),
    };
    let mut m = d.modes[i].clone();
    if m.has_speed() {
        m.speed[2] = between([m.speed[0], m.speed[1]], l.speed);
    }
    let own = m.has_bright();
    if own {
        m.bright[2] = between([m.bright[0], m.bright[1]], l.bright);
    }
    let c = packed(colour, if own { 100 } else { l.bright });
    let mut each = None;
    if m.flags & COLOURS != 0 {
        m.colour_mode = 2;
        let n = (m.own.len() as u32).clamp(m.colours[0].min(m.colours[1]), m.colours[1].max(m.colours[0])).clamp(1, 64);
        m.own = vec![c; n as usize];
    } else if m.flags & EACH != 0 {
        m.colour_mode = 1;
        each = Some(c);
    } else {
        m.colour_mode = if m.flags & RANDOM != 0 { 3 } else { 0 };
    }
    Some((i, m, each))
}

// ---------------------------------------------------------------- the protocol

struct Bytes<'a>(&'a [u8]);
impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn u16(&mut self) -> Option<usize> {
        self.take(2).map(|b| usize::from(u16::from_le_bytes([b[0], b[1]])))
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn text(&mut self) -> Option<String> {
        let n = self.u16()?;
        Some(String::from_utf8_lossy(self.take(n)?).trim_end_matches('\0').trim().to_string())
    }
}
fn read_mode(b: &mut Bytes, v: u32) -> Option<Mode> {
    let (name, value, flags) = (b.text()?, b.u32()?, b.u32()?);
    let speed = [b.u32()?, b.u32()?];
    let bright = if v >= 3 { [b.u32()?, b.u32()?] } else { [0; 2] };
    let colours = [b.u32()?, b.u32()?];
    let now = b.u32()?;
    let shine = if v >= 3 { b.u32()? } else { 0 };
    let (direction, colour_mode, n) = (b.u32()?, b.u32()?, b.u16()?);
    let own = (0..n).map(|_| b.u32()).collect::<Option<_>>()?;
    Some(Mode { name, value, flags, speed: [speed[0], speed[1], now], bright: [bright[0], bright[1], shine], colours, direction, colour_mode, own })
}
fn write_text(o: &mut Vec<u8>, s: &str) {
    let s = &s[..s.floor_char_boundary(usize::from(u16::MAX) - 1)];
    o.extend((s.len() as u16 + 1).to_le_bytes());
    o.extend(s.as_bytes());
    o.push(0);
}
fn write_mode(o: &mut Vec<u8>, m: &Mode, v: u32) {
    write_text(o, &m.name);
    let mut put = |l: &[u32]| l.iter().for_each(|x| o.extend(x.to_le_bytes()));
    put(&[m.value, m.flags, m.speed[0], m.speed[1]]);
    if v >= 3 {
        put(&m.bright[..2]);
    }
    put(&[m.colours[0], m.colours[1], m.speed[2]]);
    if v >= 3 {
        put(&m.bright[2..]);
    }
    put(&[m.direction, m.colour_mode]);
    o.extend((m.own.len() as u16).to_le_bytes());
    m.own.iter().for_each(|c| o.extend(c.to_le_bytes()));
}
fn read_device(b: &[u8], v: u32) -> Option<Device> {
    let mut b = Bytes(b);
    b.u32()?;
    let (kind, name) = (b.u32()?, b.text()?);
    let vendor = if v >= 1 { b.text()? } else { String::new() };
    for _ in 0..4 {
        b.text()?;
    }
    let (n, active) = (b.u16()?, b.u32()? as usize);
    let modes = (0..n).map(|_| read_mode(&mut b, v)).collect::<Option<_>>()?;
    let n = b.u16()?;
    let zones = (0..n).map(|_| {
        let name = b.text()?;
        b.u32()?;
        let z = Zone { name, least: b.u32()?, most: b.u32()?, leds: b.u32()? };
        let matrix = b.u16()?;
        b.take(matrix)?;
        Some(z)
    }).collect::<Option<_>>()?;
    let leds = b.u16()?;
    Some(Device { key: String::new(), kind, name, vendor, modes, active, zones, leds })
}

struct Link {
    s: TcpStream,
    version: u32,
    /// The most that a whole answer may take.
    patience: Duration,
    /// The server said that its list is another one.
    changed: bool,
}
fn late(e: &io::Error) -> bool {
    matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock)
}
impl Link {
    fn open(port: u16) -> io::Result<Self> {
        let s = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_millis(400))?;
        s.set_nodelay(true)?;
        s.set_write_timeout(Some(Duration::from_secs(5)))?;
        s.set_read_timeout(Some(Duration::from_secs(3)))?;
        let mut me = Self { s, version: 0, patience: Duration::from_secs(30), changed: false };
        me.say(0, 40, &SPEAKS.to_le_bytes())?;
        // the oldest servers say nothing to this question
        me.version = match me.hear(0, 40) {
            Ok(b) => Bytes(&b).u32().unwrap_or(0).min(SPEAKS),
            Err(e) if late(&e) => 0,
            Err(e) => return Err(e),
        };
        me.s.set_read_timeout(Some(Duration::from_secs(10)))?;
        me.say(0, 50, b"DarkHub\0")?;
        Ok(me)
    }
    fn say(&mut self, device: u32, what: u32, data: &[u8]) -> io::Result<()> {
        let mut o = b"ORGB".to_vec();
        for x in [device, what, data.len() as u32] {
            o.extend(x.to_le_bytes());
        }
        o.extend(data);
        self.s.write_all(&o)
    }
    /// `read_exact` waits its time again for every byte that comes.
    fn fill(&mut self, mut to: &mut [u8], end: Instant) -> io::Result<()> {
        while !to.is_empty() {
            if Instant::now() > end {
                return Err(io::ErrorKind::TimedOut.into());
            }
            match self.s.read(to) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => to = &mut to[n..],
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
    /// One message: the part, what it is and what it brings.
    fn message(&mut self, end: Instant) -> io::Result<(u32, u32, Vec<u8>)> {
        let bad = || io::Error::new(io::ErrorKind::InvalidData, "OpenRGB");
        let mut h = [0u8; 16];
        self.fill(&mut h, end)?;
        let mut b = Bytes(&h[4..]);
        let (device, id, n) = (b.u32().ok_or_else(bad)?, b.u32().ok_or_else(bad)?, b.u32().ok_or_else(bad)?);
        if &h[..4] != b"ORGB" || n > 16 << 20 {
            return Err(bad());
        }
        let mut data = vec![0; n as usize];
        self.fill(&mut data, end)?;
        self.changed |= id == 100;
        Ok((device, id, data))
    }
    /// The answer to a question about this part.
    fn hear(&mut self, device: u32, what: u32) -> io::Result<Vec<u8>> {
        let end = Instant::now() + self.patience;
        loop {
            let m = self.message(end)?;
            if (m.0, m.1) == (device, what) {
                return Ok(m.2);
            }
        }
    }
    /// Whether the list changed since it was read: the numbers of the parts may be others.
    fn news(&mut self) -> io::Result<bool> {
        let end = Instant::now() + self.patience;
        loop {
            self.s.set_nonblocking(true)?;
            let there = self.s.peek(&mut [0]);
            self.s.set_nonblocking(false)?;
            match there {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(_) => _ = self.message(end)?,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(self.changed),
                Err(e) => return Err(e),
            }
        }
    }
    fn devices(&mut self) -> io::Result<Vec<Device>> {
        // it says nothing about a part that left after it was counted
        match self.list() {
            Err(e) if late(&e) => self.list(),
            r => r,
        }
    }
    fn list(&mut self) -> io::Result<Vec<Device>> {
        self.changed = false;
        self.say(0, 0, &[])?;
        let n = Bytes(&self.hear(0, 0)?).u32().unwrap_or(0).min(256);
        let mut l: Vec<Device> = vec![];
        for i in 0..n {
            let v = self.version.to_le_bytes();
            self.say(i, 1, if self.version > 0 { &v } else { &[] })?;
            let b = self.hear(i, 1)?;
            let mut d = read_device(&b, self.version).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "OpenRGB: data"))?;
            // two equal sticks of memory
            let same = l.iter().filter(|x| x.name == d.name).count();
            d.key = if same == 0 { d.name.clone() } else { format!("{} #{}", d.name, same + 1) };
            l.push(d);
        }
        Ok(l)
    }
    fn put(&mut self, i: usize, d: &Device, l: &Look) -> io::Result<bool> {
        let Some((at, m, each)) = plan(d, l) else { return Ok(false) };
        let mut o = (at as u32).to_le_bytes().to_vec();
        write_mode(&mut o, &m, self.version);
        self.sized(i, 1101, o)?;
        if let Some(c) = each {
            let mut o = (d.leds as u16).to_le_bytes().to_vec();
            (0..d.leds as u16).for_each(|_| o.extend(c.to_le_bytes()));
            self.sized(i, 1050, o)?;
        }
        Ok(true)
    }
    /// Blocks that begin with their own size.
    fn sized(&mut self, device: usize, what: u32, data: Vec<u8>) -> io::Result<()> {
        let mut o = (data.len() as u32 + 4).to_le_bytes().to_vec();
        o.extend(data);
        self.say(device as u32, what, &o)
    }
    fn size(&mut self, device: usize, zone: usize, leds: u32) -> io::Result<()> {
        self.say(device as u32, 1000, &[(zone as u32).to_le_bytes(), leds.to_le_bytes()].concat())
    }
}

// ---------------------------------------------------------------- the program

/// Only from where an administrator puts programs, because it runs with the rights of DarkHub: the copy of DarkHub, or else the
/// one that the person installed.
pub fn exe() -> Option<PathBuf> {
    ours().or_else(|| Some(folder(&FOLDERID_ProgramFilesX64)?.join("OpenRGB").join(NAME)).filter(|p| p.is_file()))
}
/// The one that DarkHub downloaded, in a folder that only administrators write to.
pub fn ours() -> Option<PathBuf> {
    let there = folder(&FOLDERID_ProgramData)?.join("DarkHub-OpenRGB").is_dir();
    let dir = there.then(|| sys::admin_dir("OpenRGB").ok()).flatten()?.join(VERSION);
    program(&dir)
}
/// The package has everything inside one folder.
fn program(dir: &Path) -> Option<PathBuf> {
    let inside = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path().join(NAME));
    [dir.join(NAME)].into_iter().chain(inside).find(|p| p.is_file())
}
/// Asked to Windows and not to the environment, which any program of the person can change.
fn folder(id: &GUID) -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s.map(PathBuf::from)
    }
}

const VERSION: &str = "1.1";
/// From its author, and the loose files on purpose: the installer (.msi) also puts a service in Windows that never closes, and
/// fails whole where that service does not start. The number is the one of the file that this version of DarkHub was made with.
pub fn install(cancel: &AtomicBool) -> Result<(), String> {
    const URL: &str = "https://github.com/CalcProgrammer1/OpenRGB/releases/download/release_1.1/OpenRGB_1.1_Windows_64_8e16de2.zip";
    const SHA256: &str = "63291726c6fc84eb479ef2ee752e97e1187f6ce9c49fd27eee40ded588a8172a";
    let _one = one(PORT);
    let root = sys::admin_dir("OpenRGB")?;
    let (zip, new) = (root.join("package.zip"), root.join("new"));
    dh_core::web::download(URL, &zip, Some(SHA256), 256 << 20, cancel, |_, _| {}).map_err(|e| e.to_string())?;
    let r = unpack(&zip, &new);
    let _ = std::fs::remove_file(&zip);
    r?;
    let to = root.join(VERSION);
    if to.exists() {
        std::fs::remove_dir_all(&to).map_err(|e| e.to_string())?;
    }
    std::fs::rename(&new, &to).map_err(|e| e.to_string())
}
fn unpack(zip: &Path, to: &Path) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(to);
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    let mut c = proc::hidden(folder(&FOLDERID_System).ok_or("System32")?.join("tar.exe"));
    c.arg("-xf").arg(zip).arg("-C").arg(to);
    proc::output(c, Duration::from_secs(180)).map_err(|e| e.trim().to_string())?;
    program(to).map(|_| ()).ok_or_else(|| format!("{NAME}?"))
}
/// Waits for the one that is open to close.
pub fn remove() -> Result<(), String> {
    let _one = one(PORT);
    ours().map_or(Ok(()), |_| std::fs::remove_dir_all(sys::admin_dir("OpenRGB")?).map_err(|e| e.to_string()))
}

struct Server(std::process::Child, #[allow(dead_code, reason = "it ends the server with DarkHub")] Option<proc::Group>);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Step {
    #[default]
    Rest,
    /// Nobody answers and it is not installed.
    Missing,
    Opening,
    /// It answers and is still finding parts.
    Looking,
    Ready,
}
#[derive(Clone, Default)]
pub struct State {
    pub step: Step,
    pub devices: Vec<Device>,
    pub error: Option<String>,
}
enum Say {
    // by the key of the part: the list may change before their turn
    Look(String, Look),
    Size(String, usize, u32),
    Again,
}
/// One conversation with OpenRGB, on its own thread. It ends when this value goes, and OpenRGB with it, if DarkHub opened it.
pub struct Talk {
    state: Arc<Mutex<State>>,
    seen: Arc<Mutex<Instant>>,
    tx: Sender<Say>,
}
/// OpenRGB closes when the page is not looked at for this long: another page, the tray.
const REST: Duration = Duration::from_secs(60);
fn lock(s: &Mutex<State>) -> MutexGuard<'_, State> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}
impl Talk {
    pub fn start(wake: impl Fn() + Send + 'static) -> Self {
        Self::with(PORT, exe(), wake)
    }
    pub fn with(port: u16, exe: Option<PathBuf>, wake: impl Fn() + Send + 'static) -> Self {
        let state = Arc::new(Mutex::new(State { step: Step::Opening, ..Default::default() }));
        let (tx, rx) = channel();
        let (s, seen) = (state.clone(), Arc::new(Mutex::new(Instant::now())));
        let last = seen.clone();
        std::thread::spawn(move || {
            let away = || last.lock().unwrap_or_else(|e| e.into_inner()).elapsed() > REST;
            let e = work(port, exe, &s, &rx, &wake, &away).err();
            let mut g = lock(&s);
            if let Some(e) = e {
                *g = State { step: Step::Rest, devices: vec![], error: Some(e) };
            }
            drop(g);
            wake();
        });
        Self { state, seen, tx }
    }
    /// For a picture that stands still.
    #[cfg(test)]
    pub fn still(s: State) -> Self {
        Self { state: Arc::new(Mutex::new(s)), seen: Arc::new(Mutex::new(Instant::now())), tx: channel().0 }
    }
    /// Asking is looking. `Rest` with no error: it closed because nobody did.
    pub fn state(&self) -> State {
        *self.seen.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
        lock(&self.state).clone()
    }
    pub fn look(&self, device: &str, l: &Look) {
        let _ = self.tx.send(Say::Look(device.into(), l.clone()));
    }
    pub fn size(&self, device: &str, zone: usize, leds: u32) {
        let _ = self.tx.send(Say::Size(device.into(), zone, leds));
    }
    pub fn again(&self) {
        let _ = self.tx.send(Say::Again);
    }
}

/// The page and the looks of the start would share one OpenRGB, and the first to end would close it on the other.
fn one(port: u16) -> Option<MutexGuard<'static, ()>> {
    static ONE: Mutex<()> = Mutex::new(());
    (port == PORT).then(|| ONE.lock().unwrap_or_else(|e| e.into_inner()))
}
/// Connects to the one that is open, or opens it. The server answers before it finds the parts.
fn meet(port: u16, exe: Option<PathBuf>, over: &dyn Fn() -> bool) -> Result<Option<(Link, Option<Server>)>, String> {
    if let Ok(l) = Link::open(port) {
        return Ok(Some((l, None)));
    }
    let Some(exe) = exe else { return Ok(None) };
    let mut c = proc::hidden(&exe);
    c.args(["--server", "--noautoconnect"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    let child = c.spawn().map_err(|e| format!("{NAME}: {e}"))?;
    let group = proc::Group::new(&child);
    let mut s = Server(child, group);
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(60) && !over() {
        if let Ok(Some(c)) = s.0.try_wait() {
            return Err(format!("{NAME}: {c}"));
        }
        if let Ok(l) = Link::open(port) {
            return Ok(Some((l, Some(s))));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err(format!("{NAME}: {PORT}"))
}
/// Until the list stops growing.
fn look_around(l: &mut Link, over: &dyn Fn() -> bool, mut seen: impl FnMut(&[Device])) -> io::Result<Vec<Device>> {
    let (start, mut last, mut same) = (Instant::now(), vec![], 0);
    loop {
        let now = l.devices()?;
        same = if now.len() == last.len() { same + 1 } else { 0 };
        seen(&now);
        last = now;
        // a PC with nothing that shines gets the whole time: finding it may be slow
        if over() || start.elapsed() > Duration::from_secs(25) || same >= 4 && !last.is_empty() {
            return Ok(last);
        }
        std::thread::sleep(Duration::from_millis(700));
    }
}
fn work(port: u16, exe: Option<PathBuf>, state: &Mutex<State>, rx: &Receiver<Say>, wake: &dyn Fn(), away: &dyn Fn() -> bool) -> Result<(), String> {
    let gone = AtomicBool::new(false);
    let mut early = vec![];
    // what is asked while the list is being read is done after it
    let early = std::cell::RefCell::new(&mut early);
    let over = || {
        loop {
            match rx.try_recv() {
                Ok(s) => early.borrow_mut().push(s),
                Err(std::sync::mpsc::TryRecvError::Empty) => return gone.load(Relaxed),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => gone.store(true, Relaxed),
            }
            if gone.load(Relaxed) {
                return true;
            }
        }
    };
    let _one = one(port);
    let Some((mut link, _server)) = meet(port, exe, &over)? else {
        lock(state).step = Step::Missing;
        return Ok(());
    };
    let text = |e: io::Error| format!("OpenRGB: {e}");
    let show = |step, l: &[Device]| {
        *lock(state) = State { step, devices: l.to_vec(), error: None };
        wake();
    };
    let mut all = look_around(&mut link, &over, |l| show(Step::Looking, l)).map_err(text)?;
    show(Step::Ready, &all);
    loop {
        let mut todo: Vec<Say> = std::mem::take(&mut **early.borrow_mut());
        if todo.is_empty() {
            match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(s) => todo.push(s),
                Err(RecvTimeoutError::Timeout) if away() => {
                    *lock(state) = State::default();
                    return Ok(());
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        }
        todo.extend(rx.try_iter());
        let mut read = link.news().map_err(text)?;
        if read {
            all = link.devices().map_err(text)?;
        }
        for i in 0..todo.len() {
            match &todo[i] {
                // a finger on the wheel of colours sends dozens: only the last one of each part goes
                Say::Look(d, _) if todo[i + 1..].iter().any(|s| matches!(s, Say::Look(x, _) if x == d)) => {}
                Say::Look(d, l) => {
                    if let Some(i) = all.iter().position(|x| x.key == *d) {
                        link.put(i, &all[i], l).map_err(text)?;
                    }
                }
                Say::Size(d, z, n) => {
                    let Some(i) = all.iter().position(|x| x.key == *d) else { continue };
                    link.size(i, *z, *n).map_err(text)?;
                    std::thread::sleep(Duration::from_millis(150));
                    all = link.devices().map_err(text)?;
                    read = true;
                }
                Say::Again => {
                    if link.version >= SPEAKS {
                        _ = link.say(0, 140, &[]);
                    }
                    all = look_around(&mut link, &over, |l| show(Step::Looking, l)).map_err(text)?;
                    read = true;
                }
            }
        }
        if read {
            show(Step::Ready, &all);
        }
        // some parts are slow: twenty colours a second are enough for the eye
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The saved looks, once, when DarkHub opens. OpenRGB closes after it.
pub fn restore() {
    let s = load();
    if s.at_start && !s.looks.is_empty() {
        std::thread::spawn(move || {
            // Windows is still opening everything else
            std::thread::sleep(Duration::from_secs(12));
            _ = restore_on(PORT, exe, load);
        });
    }
}
fn restore_on(port: u16, exe: fn() -> Option<PathBuf>, saved: impl FnOnce() -> Saved) -> Result<usize, String> {
    let text = |e: io::Error| e.to_string();
    let _one = one(port);
    // only now: the page may have been in use, and its colours are the ones that the person wants
    let (s, exe) = (saved(), exe());
    if !s.at_start || s.looks.is_empty() {
        return Ok(0);
    }
    let Some((mut link, _server)) = meet(port, exe, &|| false)? else { return Ok(0) };
    let mut n = 0;
    for (i, d) in look_around(&mut link, &|| false, |_| {}).map_err(text)?.iter().enumerate() {
        if let Some(l) = s.looks.get(&d.key) {
            n += usize::from(link.put(i, d, l).map_err(text)?);
        }
    }
    // the server answers in order: this one means that the others were done
    link.devices().map_err(text)?;
    std::thread::sleep(Duration::from_millis(500));
    Ok(n)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::net::TcpListener;

    fn mode(name: &str, flags: u32) -> Mode {
        Mode { name: name.into(), value: 7, flags, speed: [0, 10, 5], bright: [0, 4, 4], colours: [1, 2], own: if flags & COLOURS != 0 { vec![0xff] } else { vec![] }, ..Default::default() }
    }
    pub fn parts() -> Vec<Device> {
        let zone = |name: &str, least, most, leds| Zone { name: name.into(), least, most, leds };
        let board = Device { key: "Paper B550".into(), kind: 0, name: "Paper B550".into(), vendor: "Paper".into(), modes: vec![mode("Direct", EACH), mode("Static", COLOURS | BRIGHT), mode("Breathing", COLOURS | SPEED | BRIGHT), mode("Rainbow", SPEED), mode("Off", 0)], active: 0, zones: vec![zone("ARGB 1", 0, 240, 0), zone("Board", 4, 4, 4)], leds: 4 };
        let ram = Device { key: "Paper RAM".into(), kind: 1, name: "Paper RAM".into(), modes: vec![mode("Direct", EACH), mode("Spectrum Cycle", 0)], zones: vec![zone("Stick", 8, 8, 8)], leds: 8, ..Default::default() };
        vec![board, ram.clone(), Device { key: "Paper RAM #2".into(), ..ram }]
    }
    fn wire(d: &Device, v: u32) -> Vec<u8> {
        let mut o = vec![];
        o.extend(d.kind.to_le_bytes());
        write_text(&mut o, &d.name);
        if v >= 1 {
            write_text(&mut o, &d.vendor);
        }
        ["what", "1.0", "", "HID: 1"].iter().for_each(|s| write_text(&mut o, s));
        o.extend((d.modes.len() as u16).to_le_bytes());
        o.extend((d.active as u32).to_le_bytes());
        d.modes.iter().for_each(|m| write_mode(&mut o, m, v));
        o.extend((d.zones.len() as u16).to_le_bytes());
        for (i, z) in d.zones.iter().enumerate() {
            write_text(&mut o, &z.name);
            [1, z.least, z.most, z.leds].iter().for_each(|x: &u32| o.extend(x.to_le_bytes()));
            // the first one has a map of its LEDs
            let map: &[u32] = if i == 0 { &[1, 1, 0] } else { &[] };
            o.extend((map.len() as u16 * 4).to_le_bytes());
            map.iter().for_each(|x| o.extend(x.to_le_bytes()));
        }
        o.extend((d.leds as u16).to_le_bytes());
        for i in 0..d.leds {
            write_text(&mut o, &format!("LED {i}"));
            o.extend([0; 4]);
        }
        o.extend((d.leds as u16).to_le_bytes());
        o.extend(vec![0; d.leds * 4]);
        [((o.len() + 4) as u32).to_le_bytes().to_vec(), o].concat()
    }
    pub type Heard = Arc<Mutex<Vec<(u32, u32, Vec<u8>)>>>;
    /// An OpenRGB of paper: it answers as `v` and writes down what it is told.
    pub fn server(v: u32) -> (u16, Heard) {
        serve(v, 0)
    }
    /// For `--shot rgb`: the parts of paper, where the real one would be.
    #[test]
    #[ignore = "stays open for 40 seconds"]
    fn paper_server() {
        serve(5, PORT);
        std::thread::sleep(Duration::from_secs(40));
    }
    fn serve(v: u32, port: u16) -> (u16, Heard) {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
        let (port, heard) = (l.local_addr().unwrap().port(), Heard::default());
        let h = heard.clone();
        std::thread::spawn(move || {
            let mut all = parts();
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut head = [0u8; 16];
                while s.read_exact(&mut head).is_ok() {
                    let mut b = Bytes(&head[4..]);
                    let (dev, id, n) = (b.u32().unwrap(), b.u32().unwrap(), b.u32().unwrap());
                    let mut data = vec![0; n as usize];
                    s.read_exact(&mut data).unwrap();
                    let mut say = |id: u32, data: &[u8]| {
                        let o = [b"ORGB".to_vec(), dev.to_le_bytes().to_vec(), id.to_le_bytes().to_vec(), (data.len() as u32).to_le_bytes().to_vec(), data.to_vec()].concat();
                        s.write_all(&o).unwrap();
                    };
                    // told to turn the board off, this one finds its parts again in another order, and says so
                    if id == 1101 && dev == 0 && data[4] == 4 {
                        all.reverse();
                        say(100, &[]);
                    }
                    match id {
                        // news nobody asked for come in between
                        40 if v > 0 => { say(100, &[]); say(40, &v.to_le_bytes()) }
                        0 => say(0, &(all.len() as u32).to_le_bytes()),
                        1 => say(1, &wire(&all[dev as usize], v.min(SPEAKS))),
                        1000 => all[dev as usize].zones[data[0] as usize].leds = u32::from(data[4]),
                        _ => {}
                    }
                    if id >= 50 {
                        h.lock().unwrap().push((dev, id, data));
                    }
                }
            }
        });
        (port, heard)
    }
    fn until(what: &str, f: impl Fn() -> bool) {
        let t = Instant::now();
        while !f() {
            assert!(t.elapsed() < Duration::from_secs(20), "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    #[test]
    fn reads_what_the_server_of_each_age_says() {
        for v in [3, 6, 1] {
            let (port, heard) = server(v);
            let mut l = Link::open(port).unwrap();
            assert_eq!(l.version, v.min(3));
            let d = l.devices().unwrap();
            assert_eq!(d.iter().map(|d| (d.key.as_str(), d.leds, d.zones.len())).collect::<Vec<_>>(), [("Paper B550", 4, 2), ("Paper RAM", 8, 1), ("Paper RAM #2", 8, 1)]);
            if v >= 3 {
                assert_eq!(d, parts());
            }
            assert_eq!(heard.lock().unwrap()[0], (0, 50, b"DarkHub\0".to_vec()));
        }
        assert!(read_device(&wire(&parts()[0], 3)[..200], 3).is_none(), "a block cut in the middle");
    }
    #[test]
    fn each_part_gets_what_it_has() {
        let p = parts();
        let red = Look { colour: [255, 0, 0], bright: 50, ..Default::default() };
        let (i, m, each) = plan(&p[0], &red).unwrap();
        assert_eq!((i, m.colour_mode, m.own.clone(), m.bright[2], each), (1, 2, vec![0xff], 2, None), "its own brightness");
        let (i, m, each) = plan(&p[1], &red).unwrap();
        assert_eq!((i, m.colour_mode, each), (0, 1, Some(0x7f)), "the colour itself gets darker");
        let off = Look { effect: Effect::Off, ..red.clone() };
        assert_eq!((plan(&p[0], &off).unwrap().0, plan(&p[1], &off).unwrap().2), (4, Some(0)));
        let of = |w: &[&str]| p[..2].iter().map(|d| common(d, w)).collect::<Vec<_>>();
        assert_eq!((of(&BREATHE), of(&RAINBOW)), (vec![Some("Breathing".into()), None], vec![Some("Rainbow".into()), Some("Spectrum Cycle".into())]));
        let slow = plan(&p[0], &Look { effect: Effect::Named("Rainbow".into()), speed: 10, ..red.clone() }).unwrap().1;
        assert_eq!((slow.speed[2], slow.colour_mode), (1, 0));
        assert!(plan(&p[1], &Look { effect: Effect::Named("Breathing".into()), ..red }).is_none());
        // a part that counts backwards
        assert_eq!((between([10, 0], 0), between([10, 0], 100), between([10, 0], 25)), (10, 0, 8));
    }
    #[test]
    fn a_whole_conversation() {
        let (port, heard) = server(5);
        let t = Talk::with(port, None, || {});
        // asked before the list is there
        t.look("Paper RAM", &Look { colour: [0, 0, 255], ..Default::default() });
        until("ready", || t.state().step == Step::Ready);
        until("blue", || heard.lock().unwrap().iter().any(|h| h.1 == 1050));
        let h = heard.lock().unwrap().iter().find(|h| h.1 == 1050).cloned().unwrap();
        assert_eq!((h.0, h.2.len(), &h.2[..10]), (1, 4 + 2 + 8 * 4, &[38, 0, 0, 0, 8, 0, 0, 0, 255, 0][..]));
        let m = heard.lock().unwrap().iter().find(|h| h.1 == 1101).cloned().unwrap();
        assert_eq!((m.0, m.2.len() as u32), (1, u32::from_le_bytes([m.2[0], m.2[1], m.2[2], m.2[3]])));
        t.size("Paper B550", 0, 60);
        until("size", || t.state().devices[0].zones[0].leds == 60);
        // the wheel of colours
        heard.lock().unwrap().clear();
        (0..200u8).for_each(|i| t.look("Paper B550", &Look { colour: [i, 0, 0], ..Default::default() }));
        until("the last", || heard.lock().unwrap().iter().any(|h| h.1 == 1101 && h.2.ends_with(&[199, 0, 0, 0])));
        assert!(heard.lock().unwrap().len() < 20, "not all of them");
    }
    #[test]
    fn puts_the_saved_ones_back() {
        let (port, heard) = server(3);
        let s = Saved { at_start: true, looks: [("Paper RAM #2".to_string(), Look::default()), ("Gone".to_string(), Look::default())].into() };
        assert_eq!(restore_on(port, || None, || s), Ok(1));
        assert!(heard.lock().unwrap().iter().filter(|h| h.1 > 1000).all(|h| h.0 == 2));
    }
    #[test]
    fn a_colour_goes_to_its_part_after_the_list_changed() {
        let (port, heard) = server(5);
        let t = Talk::with(port, None, || {});
        until("ready", || t.state().step == Step::Ready);
        t.look("Paper B550", &Look { effect: Effect::Off, ..Default::default() });
        until("off", || heard.lock().unwrap().iter().any(|h| h.1 == 1101));
        std::thread::sleep(Duration::from_millis(200));
        t.look("Paper B550", &Look { colour: [0, 0, 255], ..Default::default() });
        until("blue", || heard.lock().unwrap().iter().filter(|h| h.1 == 1101).count() == 2);
        assert_eq!(heard.lock().unwrap().iter().rfind(|h| h.1 == 1101).unwrap().0, 2, "and not to the memory that took its place");
        until("the page knows", || t.state().devices[0].name == "Paper RAM");
    }
    /// A server that answers with these bytes, one part at a time with a pause, whatever it is asked.
    fn slow(parts: Vec<Vec<u8>>, pause: u64) -> u16 {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let (mut s, parts) = (s.unwrap(), parts.clone());
                std::thread::spawn(move || parts.iter().all(|p| {
                    std::thread::sleep(Duration::from_millis(pause));
                    s.write_all(p).is_ok()
                }));
            }
        });
        port
    }
    fn packet(id: u32, n: u32) -> Vec<u8> {
        about(0, id, n)
    }
    fn about(part: u32, id: u32, n: u32) -> Vec<u8> {
        [&b"ORGB"[..], &part.to_le_bytes(), &id.to_le_bytes(), &n.to_le_bytes()].concat()
    }
    #[test]
    fn an_answer_that_never_ends_is_given_up() {
        let mut l = Link { s: TcpStream::connect((Ipv4Addr::LOCALHOST, slow([vec![packet(0, 4000)], vec![vec![7]; 60]].concat(), 100))).unwrap(), version: 3, patience: Duration::from_secs(1), changed: false };
        let t = Instant::now();
        assert!(l.devices().is_err() && t.elapsed() < Duration::from_secs(4), "{:?}: one byte at a time kept it, and nobody could remove or close OpenRGB", t.elapsed());
    }
    #[test]
    fn answers_that_make_no_sense() {
        let list = |n: u32| [packet(0, 4), n.to_le_bytes().to_vec()].concat();
        let whole = wire(&parts()[0], 3);
        let part = |b: &[u8]| [packet(1, b.len() as u32), b.to_vec()].concat();
        let mut wrong = vec![
            vec![b"HTTP/1.1 400 Bad Request\r\n\r\n".to_vec()],
            vec![packet(0, u32::MAX)],
            vec![packet(0, 0)],
            vec![list(u32::MAX), part(&[])],
            vec![list(1), part(&[0xff; 64])],
        ];
        wrong.extend((0..whole.len() - 40).step_by(97).map(|n| vec![list(1), part(&whole[..n])]));
        for w in wrong {
            let mut l = Link { s: TcpStream::connect((Ipv4Addr::LOCALHOST, slow(vec![w.concat()], 0))).unwrap(), version: 3, patience: Duration::from_secs(1), changed: false };
            l.s.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
            let r = l.devices();
            assert!(r.is_err() || r.as_ref().is_ok_and(|l| l.is_empty() || l[0].leds > 0), "{r:?}");
        }
        // names of the most that fits, and not text
        let mut o = vec![];
        write_text(&mut o, &"\u{fffd}".repeat(40_000));
        assert_eq!(usize::from(u16::from_le_bytes([o[0], o[1]])) + 2, o.len());
    }
    /// OpenRGB says nothing about a part that is no longer there.
    #[test]
    fn a_part_that_goes_away_while_the_list_is_read() {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut s, mut n) = (l.accept().unwrap().0, 3u32);
            let mut h = [0u8; 16];
            while s.read_exact(&mut h).is_ok() {
                let mut b = Bytes(&h[4..]);
                let (dev, id, more) = (b.u32().unwrap(), b.u32().unwrap(), b.u32().unwrap());
                s.read_exact(&mut vec![0; more as usize]).unwrap();
                let w = wire(&parts()[0], 3);
                match id {
                    0 => s.write_all(&[packet(0, 4), n.to_le_bytes().to_vec()].concat()).unwrap(),
                    _ if dev == 2 => n = 2,
                    _ => s.write_all(&[about(dev, 1, w.len() as u32), w].concat()).unwrap(),
                }
            }
        });
        let mut l = Link { s: TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap(), version: 3, patience: Duration::from_secs(5), changed: false };
        l.s.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        assert_eq!(l.devices().map(|l| l.len()).map_err(|e| e.to_string()), Ok(2));
    }
    /// The page was in use when DarkHub opened, and its colours are newer than the ones of the start.
    #[test]
    fn the_start_does_not_bring_old_colours_back() {
        static NOW: Mutex<[u8; 3]> = Mutex::new([9, 9, 9]);
        // somebody has a real one open
        if TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, PORT)), Duration::from_millis(300)).is_ok() {
            return;
        }
        let page = one(PORT);
        let (_, heard) = serve(3, PORT);
        let start = std::thread::spawn(|| restore_on(PORT, || None, || Saved { at_start: true, looks: [("Paper RAM".to_string(), Look { colour: *NOW.lock().unwrap(), ..Default::default() })].into() }));
        std::thread::sleep(Duration::from_millis(300));
        *NOW.lock().unwrap() = [1, 2, 3];
        drop(page);
        assert_eq!(start.join().unwrap(), Ok(1));
        assert!(heard.lock().unwrap().iter().any(|h| h.1 == 1050 && h.2.ends_with(&[1, 2, 3, 0])), "it put the colour of before");
    }
    #[test]
    fn nobody_answers() {
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port();
        let t = Talk::with(port, None, || {});
        until("missing", || t.state().step == Step::Missing);
    }
    /// Installs the real one and talks to its own parts of paper.
    #[test]
    #[ignore = "needs OpenRGB, only in the VM"]
    fn vm_the_real_one() {
        if exe().is_none() {
            install(&AtomicBool::new(false)).unwrap();
        }
        let dir = PathBuf::from(std::env::var_os("APPDATA").unwrap()).join("OpenRGB");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("OpenRGB.json"), r#"{"DebugDevices":{"devices":[{"type":"motherboard"},{"type":"dram"},{"type":"gpu"},{"type":"keyboard"}]}}"#).unwrap();
        let exe = exe().expect("OpenRGB");
        let t = Talk::with(PORT, Some(exe), || {});
        until_long(|| t.state().step == Step::Ready || t.state().error.is_some());
        let s = t.state();
        println!("{:?} {:#?}", s.error, s.devices.iter().map(|d| (&d.key, d.kind, d.leds, d.modes.iter().map(|m| &m.name).collect::<Vec<_>>(), &d.zones)).collect::<Vec<_>>());
        assert!(s.error.is_none() && !s.devices.is_empty());
        for d in &s.devices {
            t.look(&d.key, &Look { colour: [10, 200, 30], ..Default::default() });
        }
        if let Some((i, z)) = s.devices.iter().enumerate().find_map(|(i, d)| d.zones.iter().position(Zone::open).map(|z| (i, z))) {
            t.size(&s.devices[i].key, z, 12);
            until_long(|| t.state().devices[i].zones[z].leds == 12);
        }
        std::thread::sleep(Duration::from_secs(2));
        assert!(t.state().error.is_none(), "{:?}", t.state().error);
        drop(t);
        assert_eq!(remove(), Ok(()));
        assert!(ours().is_none() && TcpStream::connect((Ipv4Addr::LOCALHOST, PORT)).is_err(), "nothing of it stays behind");
    }
    /// The package has one folder with everything, and something that is not it says so.
    #[test]
    fn the_package_opens() {
        let d = std::env::temp_dir().join(format!("dh-rgb-zip-{}", std::process::id()));
        let inside = d.join("OpenRGB Windows 64-bit");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::write(inside.join(NAME), "x").unwrap();
        let tar = |file: &str, what: &str| {
            let mut c = proc::hidden(folder(&FOLDERID_System).unwrap().join("tar.exe"));
            c.current_dir(&d).args(["-a", "-cf", file, what]);
            proc::output(c, Duration::from_secs(20)).unwrap();
        };
        tar("ok.zip", "OpenRGB Windows 64-bit");
        std::fs::write(d.join("other.txt"), "x").unwrap();
        tar("bad.zip", "other.txt");
        assert_eq!(unpack(&d.join("ok.zip"), &d.join("new")), Ok(()));
        assert_eq!(program(&d.join("new")).unwrap(), d.join("new").join("OpenRGB Windows 64-bit").join(NAME));
        assert!(unpack(&d.join("bad.zip"), &d.join("new")).is_err(), "what was there before does not count");
        std::fs::remove_dir_all(&d).unwrap();
    }
    fn until_long(f: impl Fn() -> bool) {
        let t = Instant::now();
        while !f() {
            assert!(t.elapsed() < Duration::from_secs(90));
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}
