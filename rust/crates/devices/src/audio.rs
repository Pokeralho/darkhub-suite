//! The sound of Windows: devices, volumes and the programs that play. A thread of its own asks and changes; the page only shows
//! what it left. After each change everything is read again, so what is shown is what Windows says and not what was asked.
use crate::sign;
use dh_core::i18n::Lang;
use dh_core::{settings, sys};
use eframe::egui::{Context, ViewportId};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows::Win32::Devices::FunctionDiscovery::{PKEY_Device_DeviceDesc, PKEY_DeviceInterface_FriendlyName};
use windows::Win32::Foundation::{CloseHandle, PROPERTYKEY};
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::Win32::System::Threading::*;
use windows::Win32::System::Variant::VT_BLOB;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::core::{BSTR, GUID, HRESULT, HSTRING, IUnknown, Interface, PCWSTR, PWSTR};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Other,
    Speakers,
    Headphones,
    /// With a microphone: the output or the input of it.
    Headset,
    Microphone,
    /// The sound of a monitor or a television, by HDMI or DisplayPort.
    Screen,
    Digital,
    Line,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Format {
    pub hz: u32,
    pub bits: u16,
    pub channels: u16,
    /// Which speakers, one bit each. 0: Windows did not say.
    pub mask: u32,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub id: String,
    pub input: bool,
    /// "Speakers", as the user may have renamed it.
    pub name: String,
    /// "Realtek(R) Audio"
    pub card: String,
    pub kind: Kind,
    pub format: Option<Format>,
    pub volume: Option<f32>,
    pub mute: bool,
    /// The one of everything, and the one of calls.
    pub main: bool,
    pub calls: bool,
    pub level: f32,
    /// Programs that are recording from it.
    pub users: Vec<String>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Program {
    /// The file, in small letters; "" is Windows itself.
    pub key: String,
    pub exe: String,
    pub name: String,
    pub volume: f32,
    pub mute: bool,
    pub level: f32,
    pub playing: bool,
}
#[derive(Clone, Debug, Default)]
pub struct State {
    /// It was read at least once.
    pub ready: bool,
    pub devices: Vec<Device>,
    pub programs: Vec<Program>,
    /// The order that was carried out last.
    pub done: u64,
    /// Which order failed, and what Windows said.
    pub failed: Option<(u64, String)>,
    pub muted_by_us: Vec<String>,
    /// Unplugged while they were muted by us: they open when they come back.
    pub away: Vec<String>,
}

#[derive(Clone, Debug)]
pub enum Order {
    /// `calls` only: the program of calls gets another one.
    Prefer { id: String, calls: bool },
    Volume(String, f32),
    Mute(String, bool),
    ProgramVolume(String, f32),
    ProgramMute(String, bool),
    /// Hears how loud the microphone is, until this instant. None: stop.
    Listen(Option<(String, Instant)>),
    /// Every microphone at once; the sign is for whoever pressed the shortcut in a game.
    Silence { sign: Option<Lang> },
}

/// What this program muted, so that it can give it back.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Record {
    pub muted: Vec<String>,
    pub away: Vec<String>,
}
const RECORD: &str = "sound-muted.json";
/// Something is still muted by us, from the last time.
pub fn owes() -> bool {
    settings::load::<Record>(RECORD) != Record::default()
}
/// What stays of `ours` after opening them. `open`: whether Windows did it, `None` for one that is not plugged in.
fn after(ours: &[String], open: impl Fn(&String) -> Option<bool>) -> Record {
    let mut r = Record::default();
    for id in ours {
        match open(id) {
            Some(true) => {}
            Some(false) => r.muted.push(id.clone()),
            None => r.away.push(id.clone()),
        }
    }
    r
}

struct Shared {
    state: Mutex<State>,
    born: Instant,
    /// When the page was drawn last, in ms after `born`; 0: another page is open.
    seen: AtomicU64,
}
impl Shared {
    fn new(state: State) -> Self {
        Self { state: Mutex::new(state), born: Instant::now(), seen: AtomicU64::new(0) }
    }
    fn now(&self) -> u64 {
        self.born.elapsed().as_millis() as u64 + 1
    }
    /// A window that is minimized or behind a game says nothing: it only stops drawing.
    fn watched(&self) -> bool {
        self.fresh(self.seen.load(Relaxed))
    }
    fn fresh(&self, mark: u64) -> bool {
        mark != 0 && self.now().saturating_sub(mark) < 2500
    }
}
pub struct Engine {
    shared: Arc<Shared>,
    orders: Mutex<(u64, Sender<(u64, Order)>)>,
}
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
impl Engine {
    pub fn start(ctx: &Context) -> Arc<Self> {
        sys::keep_com();
        let r = settings::load::<Record>(RECORD);
        let shared = Arc::new(Shared::new(State { muted_by_us: r.muted, away: r.away, ..Default::default() }));
        let (tx, rx) = channel();
        let (s, ctx) = (shared.clone(), ctx.clone());
        std::thread::spawn(move || run(&s, &rx, &ctx));
        Arc::new(Self { shared, orders: Mutex::new((0, tx)) })
    }
    /// The number of the order: done when `State::done` reached it.
    pub fn send(&self, o: Order) -> u64 {
        let mut l = lock(&self.orders);
        l.0 += 1;
        let _ = l.1.send((l.0, o));
        l.0
    }
    /// In each picture of the page, and once when it is left. `true`: it had changed, and no microphone is heard any more.
    pub fn seen(&self, on: bool) -> bool {
        let s = &self.shared;
        let was = s.seen.swap(if on { s.now() } else { 0 }, Relaxed);
        let new = s.fresh(was) != on;
        if new {
            self.send(Order::Listen(None)); // wakes it, and no microphone stays open behind a hidden page
        }
        new
    }
    pub fn state(&self) -> State {
        lock(&self.shared.state).clone()
    }
    /// With nothing behind, to try the drawing.
    #[cfg(any(test, debug_assertions))]
    pub fn deaf(state: State) -> Arc<Self> {
        Arc::new(Self { shared: Arc::new(Shared::new(state)), orders: Mutex::new((0, channel().0)) })
    }
}

/// Which microphones the shortcut changes, and to what. All of them: nobody knows which one a program chose. On the way back only
/// the ones that it muted; without any, the one in use.
pub fn silence(l: &[Device], ours: &[String]) -> (bool, Vec<String>) {
    let mics = || l.iter().filter(|d| d.input && d.volume.is_some());
    let open: Vec<_> = mics().filter(|d| !d.mute).map(|d| d.id.clone()).collect();
    // the one in use decides: another one that is open does not turn the shortcut around
    let muted = match mics().find(|d| d.main || d.calls) {
        Some(d) => d.mute,
        None => open.is_empty(),
    };
    if !muted {
        return (true, open);
    }
    let back: Vec<_> = mics().filter(|d| d.mute && ours.contains(&d.id)).map(|d| d.id.clone()).collect();
    (false, if back.is_empty() { mics().filter(|d| d.mute && (d.main || d.calls)).map(|d| d.id.clone()).collect() } else { back })
}

// ---- the thread

/// What is kept open of each device and program: asking for it anew thirty times a second would cost more than the sound.
#[derive(Default)]
struct Open {
    volumes: HashMap<String, IAudioEndpointVolume>,
    meters: HashMap<String, IAudioMeterInformation>,
    programs: Vec<(String, IAudioSessionControl2, ISimpleAudioVolume, IAudioMeterInformation)>,
    /// Name of each file that was seen.
    names: HashMap<String, String>,
    ear: Option<(String, Ear)>,
}
const LOOK: Duration = Duration::from_millis(1500);
const FRAME: Duration = Duration::from_millis(33);
/// How often one that was unplugged is looked for, with the page closed.
const BACK: Duration = Duration::from_secs(5);

fn run(s: &Shared, rx: &Receiver<(u64, Order)>, ctx: &Context) {
    let mut o = Open::default();
    let mut look = Instant::now();
    let mut until: Option<Instant> = None;
    loop {
        let seen = s.watched();
        let first = if seen {
            match rx.recv_timeout(FRAME) {
                Ok(x) => Some(x),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            o = Open { names: std::mem::take(&mut o.names), ..Default::default() }; // nothing of Windows is held for nobody
            let away = !lock(&s.state).away.is_empty();
            match if away { rx.recv_timeout(BACK) } else { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) } {
                Ok(x) => Some(x),
                Err(RecvTimeoutError::Timeout) => {
                    come_back(s);
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        };
        let mut again = false;
        let mut done = None;
        let mut failed = None;
        for (n, order) in first.into_iter().chain(rx.try_iter()) {
            done = Some(n);
            if let Order::Listen(l) = order {
                o.ear = None;
                until = None;
                if let Some((id, end)) = l {
                    match Ear::open(&id) {
                        Ok(e) => (o.ear, until) = (Some((id, e)), Some(end)),
                        Err(e) => failed = Some((n, e.message())),
                    }
                }
                again |= s.watched();
                continue;
            }
            if let Err(e) = carry_out(&mut o, &order, s) {
                failed = Some((n, e.message()));
            }
            again = true;
        }
        if until.is_some_and(|u| Instant::now() > u) {
            (o.ear, until) = (None, None);
        }
        if again || seen && Instant::now() >= look {
            look = Instant::now() + LOOK;
            come_back(s);
            let read = read(&mut o);
            let mut l = lock(&s.state);
            match read {
                Ok((d, p)) => (l.devices, l.programs, l.ready) = (d, p, true),
                Err(e) => failed = failed.or(Some((0, e.message()))),
            }
        }
        // Windows is asked without the lock, which every page takes for the badge: a device that hangs would freeze the window
        let mut new = lock(&s.state).clone();
        if seen {
            levels(&o, &mut new, o.ear.as_ref().map(|e| e.0.as_str()));
        }
        if let Some((_, e)) = &mut o.ear {
            e.throw_away();
        }
        let mut l = lock(&s.state);
        l.done = done.unwrap_or(l.done);
        if done.is_some() || failed.is_some() {
            l.failed = failed;
        }
        // in silence nothing moves, and nothing is drawn
        let news = again || done.is_some() || l.devices != new.devices || l.programs != new.programs;
        (l.devices, l.programs) = (new.devices, new.programs);
        drop(l);
        if news {
            ctx.request_repaint_of(ViewportId::ROOT);
        }
    }
}
/// Level and volume, which change all the time.
fn levels(o: &Open, s: &mut State, ear: Option<&str>) {
    let peak = |m: Option<&IAudioMeterInformation>| m.and_then(|m| unsafe { m.GetPeakValue() }.ok()).unwrap_or(0.0);
    for d in &mut s.devices {
        if let Some(v) = o.volumes.get(&d.id) {
            (d.volume, d.mute) = volume(v);
        }
        // a microphone says something only while it is tested
        let on = if d.input { ear == Some(&d.id) } else { d.main || d.calls };
        d.level = if on { peak(o.meters.get(&d.id)) } else { 0.0 };
    }
    for p in &mut s.programs {
        p.level = 0.0;
        for (_, c, v, m) in o.programs.iter().filter(|x| x.0 == p.key) {
            unsafe {
                p.level = p.level.max(peak(Some(m)));
                p.playing |= c.GetState().is_ok_and(|s| s == AudioSessionStateActive);
                if let (Ok(x), Ok(q)) = (v.GetMasterVolume(), v.GetMute()) {
                    (p.volume, p.mute) = (x, q.as_bool());
                }
            }
        }
    }
}
fn volume(v: &IAudioEndpointVolume) -> (Option<f32>, bool) {
    unsafe { (v.GetMasterVolumeLevelScalar().ok(), v.GetMute().is_ok_and(|m| m.as_bool())) }
}

fn all() -> windows::core::Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}
/// A text that Windows made and that is ours to free.
unsafe fn own(p: PWSTR) -> String {
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0.cast()));
        s
    }
}
fn text(p: &IPropertyStore, k: &PROPERTYKEY) -> String {
    unsafe { p.GetValue(k) }.ok().and_then(|v| BSTR::try_from(&v).ok()).map(|b| b.to_string()).unwrap_or_default()
}
/// "5- fifine Microphone": Windows numbers a device each time it goes into another port.
fn plain(s: &str) -> String {
    match s.split_once("- ") {
        Some((n, rest)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && !rest.is_empty() => rest.into(),
        _ => s.into(),
    }
}
fn kind(factor: u32, input: bool) -> Kind {
    // EndpointFormFactor
    match factor {
        1 => Kind::Speakers,
        3 => Kind::Headphones,
        5 | 6 => Kind::Headset,
        4 => Kind::Microphone,
        9 => Kind::Screen,
        7 | 8 => Kind::Digital,
        2 => Kind::Line,
        _ if input => Kind::Microphone,
        _ => Kind::Other,
    }
}
/// The start of a WAVEFORMATEX, and of the longer one when it is one.
fn format(b: &[u8]) -> Option<Format> {
    let two = |i: usize| Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?));
    let four = |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let long = two(0)? == 0xFFFE && b.len() >= 40;
    // 24 bits travel in 32; the longer one says how many are of sound
    let bits = if long { two(18)?.min(two(14)?) } else { two(14)? };
    let f = Format { hz: four(4)?, bits, channels: two(2)?, mask: if long { four(20)? } else { 0 } };
    (f.hz > 0 && f.channels > 0).then_some(f)
}
fn format_of(p: &IPropertyStore) -> Option<Format> {
    unsafe {
        let v: PROPVARIANT = p.GetValue(&PKEY_AudioEngine_DeviceFormat).ok()?;
        let i = &v.Anonymous.Anonymous;
        if i.vt != VT_BLOB || i.Anonymous.blob.pBlobData.is_null() {
            return None;
        }
        format(std::slice::from_raw_parts(i.Anonymous.blob.pBlobData, i.Anonymous.blob.cbSize as usize))
    }
}

fn read(o: &mut Open) -> windows::core::Result<(Vec<Device>, Vec<Program>)> {
    let mut l = vec![];
    let mut programs: Vec<Program> = vec![];
    let mut sessions = vec![];
    unsafe {
        let all = all()?;
        // no device at all is not an error
        let main = |flow, role| all.GetDefaultAudioEndpoint(flow, role).and_then(|d| d.GetId()).map(|p| own(p)).unwrap_or_default();
        for (flow, input) in [(eRender, false), (eCapture, true)] {
            let (main, calls) = (main(flow, eConsole), main(flow, eCommunications));
            let c = all.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
            for i in 0..c.GetCount()? {
                // one can go away in the middle: the others are still there
                let Ok(d) = c.Item(i) else { continue };
                let (Ok(id), Ok(p)) = (d.GetId().map(|p| own(p)), d.OpenPropertyStore(STGM_READ)) else { continue };
                if !o.volumes.contains_key(&id) && let Ok(v) = d.Activate(CLSCTX_ALL, None) {
                    o.volumes.insert(id.clone(), v);
                }
                if !o.meters.contains_key(&id) && let Ok(m) = d.Activate(CLSCTX_ALL, None) {
                    o.meters.insert(id.clone(), m);
                }
                let (volume, mute) = o.volumes.get(&id).map(volume).unwrap_or_default();
                let factor = p.GetValue(&PKEY_AudioEndpoint_FormFactor).ok().and_then(|v| u32::try_from(&v).ok()).unwrap_or(10);
                let mut users = vec![];
                for (key, exe, name, c) in of_device(&d, &mut o.names).unwrap_or_default() {
                    let playing = c.GetState().is_ok_and(|s| s == AudioSessionStateActive);
                    if input {
                        if playing && !users.contains(&name) {
                            users.push(name);
                        }
                        continue;
                    }
                    let (Ok(v), Ok(m)) = (c.cast::<ISimpleAudioVolume>(), c.cast::<IAudioMeterInformation>()) else { continue };
                    match programs.iter_mut().find(|p| p.key == key) {
                        Some(p) => p.playing |= playing,
                        None => programs.push(Program { key: key.clone(), exe, name, volume: v.GetMasterVolume().unwrap_or(1.0), mute: v.GetMute().is_ok_and(|m| m.as_bool()), level: 0.0, playing }),
                    }
                    sessions.push((key, c, v, m));
                }
                l.push(Device { main: id == main, calls: id == calls, id, input, name: text(&p, &PKEY_Device_DeviceDesc), card: plain(&text(&p, &PKEY_DeviceInterface_FriendlyName)), kind: kind(factor, input), format: format_of(&p), volume, mute, level: 0.0, users });
            }
        }
    }
    let there = |id: &String| l.iter().any(|d| d.id == *id);
    o.volumes.retain(|k, _| there(k));
    o.meters.retain(|k, _| there(k));
    o.programs = sessions;
    // the ones in use first, and each one always in its place
    l.sort_by_key(|d| (d.input, !d.main, !d.calls, d.card.to_lowercase(), d.name.to_lowercase()));
    programs.sort_by_key(|p| (p.key.is_empty(), p.name.to_lowercase()));
    Ok((l, programs))
}
/// Key, file, name and session of each program with this device.
unsafe fn of_device(d: &IMMDevice, names: &mut HashMap<String, String>) -> windows::core::Result<Vec<(String, String, String, IAudioSessionControl2)>> {
    unsafe {
        let m: IAudioSessionManager2 = d.Activate(CLSCTX_ALL, None)?;
        let e = m.GetSessionEnumerator()?;
        let mut l = vec![];
        for i in 0..e.GetCount()? {
            let Ok(c) = e.GetSession(i).and_then(|c| c.cast::<IAudioSessionControl2>()) else { continue };
            if c.GetState().is_ok_and(|s| s == AudioSessionStateExpired) {
                continue;
            }
            // S_OK: the sounds of Windows
            if c.IsSystemSoundsSession().0 == 0 {
                l.push((String::new(), String::new(), String::new(), c));
                continue;
            }
            // a program that ended leaves its session for a while
            let Some(exe) = c.GetProcessId().ok().and_then(|p| file_of(p)) else { continue };
            let name = names.entry(exe.clone()).or_insert_with(|| name_of(&exe)).clone();
            l.push((exe.to_lowercase(), exe, name, c));
        }
        Ok(l)
    }
}
fn file_of(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut b, mut n) = ([0u16; 1024], 1024);
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n);
        let _ = CloseHandle(h);
        r.ok()?;
        Some(String::from_utf16_lossy(&b[..n as usize])).filter(|s| !s.is_empty())
    }
}
/// What the program calls itself, or the name of its file.
fn name_of(exe: &str) -> String {
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    let file = exe.rsplit('\\').next().unwrap_or(exe);
    let plain = file.rsplit_once('.').map_or(file, |f| f.0).to_string();
    if exe.starts_with(r"\\") {
        return plain; // another computer could take long to answer
    }
    let said = || unsafe {
        let f = HSTRING::from(exe);
        let mut b = vec![0u8; GetFileVersionInfoSizeW(&f, None) as usize];
        if b.is_empty() || GetFileVersionInfoW(&f, None, b.len() as u32, b.as_mut_ptr().cast()).is_err() {
            return None;
        }
        let get = |k: &str| {
            let (mut p, mut l) = (std::ptr::null_mut(), 0u32);
            (VerQueryValueW(b.as_ptr().cast(), &HSTRING::from(k), &mut p, &mut l).as_bool() && !p.is_null()).then_some((p, l as usize))
        };
        let [lang, page] = get(r"\VarFileInfo\Translation").filter(|t| t.1 >= 4)?.0.cast::<[u16; 2]>().read_unaligned();
        let (p, l) = get(&format!(r"\StringFileInfo\{lang:04x}{page:04x}\FileDescription"))?;
        let s: Vec<u16> = (0..l).map(|i| p.cast::<u16>().add(i).read_unaligned()).take_while(|c| *c != 0).collect();
        Some(String::from_utf16_lossy(&s).trim().to_string()).filter(|s| !s.is_empty() && s.chars().count() <= 40)
    };
    said().unwrap_or(plain)
}

/// The class behind the list of devices of Windows. Microsoft never wrote about it, but its Settings, and every program that
/// changes the default device, have used this same one since Windows 7: there is no other way.
const POLICY: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const POLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
fn prefer(id: &str, roles: &[ERole]) -> windows::core::Result<()> {
    type SetDefault = unsafe extern "system" fn(*mut c_void, PCWSTR, ERole) -> HRESULT;
    unsafe {
        let u: IUnknown = CoCreateInstance(&POLICY, None, CLSCTX_ALL)?;
        let mut p = std::ptr::null_mut();
        u.query(&POLICY_CONFIG, &mut p).ok()?;
        // SAFETY: Windows gave this interface, whose 14th function has this shape; the reference that came is given back.
        let owner = IUnknown::from_raw(p);
        let set: SetDefault = std::mem::transmute::<*const c_void, SetDefault>(*(*p.cast::<*const *const c_void>()).add(13));
        let id = HSTRING::from(id);
        for r in roles {
            set(owner.as_raw(), PCWSTR(id.as_ptr()), *r).ok()?;
        }
    }
    Ok(())
}
fn is_main(id: &str, input: bool, role: ERole) -> bool {
    all().and_then(|a| unsafe { a.GetDefaultAudioEndpoint(if input { eCapture } else { eRender }, role)?.GetId() }).is_ok_and(|p| unsafe { own(p) } == id)
}

fn carry_out(o: &mut Open, order: &Order, s: &Shared) -> windows::core::Result<()> {
    // a hidden page left nothing open
    if o.volumes.is_empty() {
        let (d, p) = read(o)?;
        let mut l = lock(&s.state);
        (l.devices, l.programs, l.ready) = (d, p, true);
    }
    let gone = || windows::core::Error::from_hresult(AUDCLNT_E_DEVICE_INVALIDATED);
    unsafe {
        match order {
            Order::Prefer { id, calls } => {
                let input = lock(&s.state).devices.iter().find(|d| d.id == *id).ok_or_else(gone)?.input;
                let roles: &[ERole] = if *calls { &[eCommunications] } else { &[eConsole, eMultimedia] };
                prefer(id, roles)?;
                // it can answer that all is well and change nothing
                if !is_main(id, input, roles[0]) {
                    return Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL));
                }
            }
            Order::Volume(id, v) => o.volumes.get(id).ok_or_else(gone)?.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), std::ptr::null())?,
            Order::Mute(id, on) => {
                o.volumes.get(id).ok_or_else(gone)?.SetMute(*on, std::ptr::null())?;
                if !*on {
                    remember(s, |r| r.muted.retain(|x| x != id)); // the person opened it: it is no longer ours to open
                }
            }
            Order::ProgramVolume(k, v) => {
                for p in o.programs.iter().filter(|p| p.0 == *k) {
                    p.2.SetMasterVolume(v.clamp(0.0, 1.0), std::ptr::null())?;
                }
            }
            Order::ProgramMute(k, on) => {
                for p in o.programs.iter().filter(|p| p.0 == *k) {
                    p.2.SetMute(*on, std::ptr::null())?;
                }
            }
            Order::Silence { sign } => {
                // read now: the ones of the last look may be old
                let (d, _) = read(o)?;
                let ours = lock(&s.state).muted_by_us.clone();
                let (on, which) = silence(&d, &ours);
                if on {
                    // written before: if the program ends here, the next start knows what to open
                    remember(s, |r| {
                        let away = std::mem::take(&mut r.away);
                        r.muted.extend(which.iter().filter(|w| !ours.contains(w)).cloned().chain(away));
                    });
                }
                let mut bad = None;
                for id in &which {
                    if let Some(Err(e)) = o.volumes.get(id).map(|v| v.SetMute(on, std::ptr::null())) {
                        bad = Some(e);
                    }
                }
                if !on {
                    // one that does not answer was unplugged in this very moment, and is still muted
                    let left = after(&ours, |id| o.volumes.get(id).and_then(|v| v.GetMute().ok()).map(|m| !m.as_bool()));
                    remember(s, |r| {
                        r.muted = left.muted;
                        r.away.extend(left.away);
                    });
                }
                if let Some(lang) = sign {
                    // what Windows says now, not what was asked
                    let now = which.iter().filter_map(|w| o.volumes.get(w)).all(|v| volume(v).1 == on);
                    sign::show(*lang, if d.iter().all(|d| !d.input) || which.is_empty() || !now { None } else { Some(on) });
                }
                if let Some(e) = bad {
                    return Err(e);
                }
            }
            Order::Listen(_) => {}
        }
    }
    Ok(())
}
/// Only this thread changes the list, so it is written without the lock.
fn remember(s: &Shared, f: impl FnOnce(&mut Record)) {
    let was = { let l = lock(&s.state); Record { muted: l.muted_by_us.clone(), away: l.away.clone() } };
    let mut r = was.clone();
    f(&mut r);
    if was != r {
        { let mut l = lock(&s.state); (l.muted_by_us, l.away) = (r.muted.clone(), r.away.clone()); }
        let _ = settings::save(RECORD, &r);
    }
}
/// Opens the ones that were unplugged while muted and are here again.
fn come_back(s: &Shared) {
    let away = lock(&s.state).away.clone();
    if away.is_empty() {
        return;
    }
    let open = |id: &String| -> windows::core::Result<()> {
        // SAFETY: a name that Windows gave, and interfaces that end here
        unsafe {
            let d = all()?.GetDevice(&HSTRING::from(id))?;
            if d.GetState()? != DEVICE_STATE_ACTIVE {
                return Err(windows::core::Error::from_hresult(AUDCLNT_E_DEVICE_INVALIDATED));
            }
            d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)?.SetMute(false, std::ptr::null())
        }
    };
    let left: Vec<String> = away.into_iter().filter(|id| open(id).is_err()).collect();
    remember(s, |r| r.away = left);
}
/// The microphones that the shortcut muted are opened again: without DarkHub there would be no shortcut to do it.
pub fn give_back(ours: &[String], away: &[String]) {
    sys::keep_com();
    let mut o = Open::default();
    if read(&mut o).is_err() {
        return;
    }
    let mut left = after(ours, |id| o.volumes.get(id).map(|v| unsafe { v.SetMute(false, std::ptr::null()) }.is_ok()));
    left.away.extend_from_slice(away);
    let _ = settings::save(RECORD, &left);
}

// ---- hearing how loud a microphone is

/// Windows measures only a microphone that somebody has open. What it hears is thrown away, unread.
struct Ear {
    client: IAudioClient,
    from: IAudioCaptureClient,
}
impl Ear {
    fn open(id: &str) -> windows::core::Result<Self> {
        unsafe {
            let d = all()?.GetDevice(&HSTRING::from(id))?;
            let client: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
            let f = client.GetMixFormat()?;
            let r = client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 5_000_000, 0, f, None);
            CoTaskMemFree(Some(f.cast()));
            r?;
            let from = client.GetService()?;
            client.Start()?;
            Ok(Self { client, from })
        }
    }
    fn throw_away(&mut self) {
        unsafe {
            while self.from.GetNextPacketSize().is_ok_and(|n| n > 0) {
                let (mut p, mut n, mut flags) = (std::ptr::null_mut(), 0, 0);
                if self.from.GetBuffer(&mut p, &mut n, &mut flags, None, None).is_err() || self.from.ReleaseBuffer(n).is_err() {
                    break;
                }
            }
        }
    }
}
impl Drop for Ear {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

// ---- the tone of a speaker

/// The tone of one channel of one device, until it ends or another one starts.
#[derive(Default)]
pub struct Tone {
    now: Arc<Mutex<Option<(String, u16)>>>,
    stop: Arc<AtomicBool>,
}
/// How long, and the two notes of it: low first, so that a small speaker is also heard.
const LONG: f32 = 1.1;
/// The value of the tone at a moment, from -1 to 1: soft at both ends, or it would click.
fn wave(at: f32) -> f32 {
    if !(0.0..LONG).contains(&at) {
        return 0.0;
    }
    let half = LONG / 2.0;
    let (t, hz) = if at < half { (at, 440.0) } else { (at - half, 660.0) };
    let soft = (t / 0.02).min((half - t) / 0.12).clamp(0.0, 1.0);
    0.22 * soft * (std::f32::consts::TAU * hz * t).sin()
}
impl Tone {
    pub fn now(&self) -> Option<(String, u16)> {
        lock(&self.now).clone()
    }
    pub fn stop(&self) {
        self.stop.store(true, Relaxed);
    }
    /// `failed` gets what Windows said.
    pub fn play(&mut self, ctx: &Context, id: &str, channel: u16, failed: Arc<Mutex<Option<String>>>) {
        self.stop();
        self.stop = Arc::default();
        let what = Some((id.to_string(), channel));
        self.now = Arc::new(Mutex::new(what));
        let (stop, now, id, ctx) = (self.stop.clone(), self.now.clone(), id.to_string(), ctx.clone());
        std::thread::spawn(move || {
            sys::keep_com();
            if let Err(e) = unsafe { sound(&id, channel, &stop) } {
                *lock(&failed) = Some(e.message());
            }
            *lock(&now) = None;
            ctx.request_repaint_of(ViewportId::ROOT);
        });
    }
}
impl Drop for Tone {
    fn drop(&mut self) {
        self.stop();
    }
}
unsafe fn sound(id: &str, channel: u16, stop: &AtomicBool) -> windows::core::Result<()> {
    unsafe {
        let d = all()?.GetDevice(&HSTRING::from(id))?;
        let client: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
        let f = client.GetMixFormat()?;
        let w = f.read_unaligned();
        // the mixer of Windows works in decimals of 32 bits; anything else is refused by itself in Initialize
        let float = w.wBitsPerSample == 32 && (w.wFormatTag == 3 || w.wFormatTag == 0xFFFE && (*f.cast::<WAVEFORMATEXTENSIBLE>()).SubFormat.data1 == 3);
        let r = if float { client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 1_000_000, 0, f, None) } else { Err(windows::core::Error::from_hresult(AUDCLNT_E_UNSUPPORTED_FORMAT)) };
        CoTaskMemFree(Some(f.cast()));
        r?;
        let to: IAudioRenderClient = client.GetService()?;
        let (size, hz, channels) = (client.GetBufferSize()?, w.nSamplesPerSec as f32, usize::from(w.nChannels));
        let end = (LONG * hz) as u64;
        let mut at = 0u64;
        let mut started = false;
        // a tenth of silence behind it, so that its end is heard before the stop
        while at < end + u64::from(size) && !stop.load(Relaxed) {
            let room = size - client.GetCurrentPadding()?;
            if room > 0 {
                let b = to.GetBuffer(room)?.cast::<f32>();
                let b = std::slice::from_raw_parts_mut(b, room as usize * channels);
                for (i, frame) in b.chunks_exact_mut(channels).enumerate() {
                    frame.fill(0.0);
                    if let Some(x) = frame.get_mut(usize::from(channel)) {
                        *x = wave((at + i as u64) as f32 / hz);
                    }
                }
                to.ReleaseBuffer(room, 0)?;
                at += u64::from(room);
            }
            if !started {
                client.Start()?;
                started = true;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        client.Stop()
    }
}

/// The place of each channel around who listens, in degrees from the front, to the right. None: the one of the low notes.
pub fn places(f: &Format) -> Vec<(u32, Option<f32>)> {
    let names = [(0x1, Some(-30.0)), (0x2, Some(30.0)), (0x4, Some(0.0)), (0x8, None), (0x10, Some(-140.0)), (0x20, Some(140.0)), (0x40, Some(-15.0)), (0x80, Some(15.0)), (0x100, Some(180.0)), (0x200, Some(-95.0)), (0x400, Some(95.0))];
    let mask = match (f.mask, f.channels) {
        (0, 1) => 0x4,
        (0, 2) => 0x3,
        (0, 4) => 0x33,
        (0, 6) => 0x3F,
        (0, 8) => 0x63F,
        (m, _) => m,
    };
    // the channels come in the order of the bits
    names.into_iter().filter(|n| mask & n.0 != 0).take(usize::from(f.channels)).collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn device(id: &str, input: bool, main: bool, mute: bool) -> Device {
        Device { id: id.into(), input, name: id.into(), card: "USB Audio".into(), kind: if input { Kind::Microphone } else { Kind::Headphones }, volume: Some(0.5), mute, main, calls: main, format: Some(Format { hz: 48000, bits: 24, channels: 2, mask: 3 }), ..Default::default() }
    }
    #[test]
    fn the_shortcut_mutes_all_and_opens_its_own() {
        let s = |l: &[&str]| l.iter().map(ToString::to_string).collect::<Vec<_>>();
        let mut l = vec![device("out", false, true, false), device("mic", true, true, false), device("cam", true, false, false), device("old", true, false, true)];
        assert_eq!(silence(&l, &[]), (true, s(&["mic", "cam"])));
        // back: the one that was muted before stays so
        l[1].mute = true;
        l[2].mute = true;
        assert_eq!(silence(&l, &s(&["mic", "cam"])), (false, s(&["mic", "cam"])));
        // the person opened the camera in the meantime: the one in use decides
        l[2].mute = false;
        assert_eq!(silence(&l, &s(&["mic", "cam"])), (false, s(&["mic"])));
        // muted by somebody else: the one in use opens
        l[2].mute = true;
        assert_eq!(silence(&l, &[]), (false, s(&["mic"])));
        assert!(silence(&l[..1], &[]).1.is_empty(), "no microphone, nothing to change");
    }
    /// One that is unplugged is not forgotten, and one that Windows refused stays ours.
    #[test]
    fn what_is_still_owed() {
        let s = |l: &[&str]| l.iter().map(ToString::to_string).collect::<Vec<_>>();
        let r = after(&s(&["here", "gone", "stuck"]), |id| match id.as_str() { "here" => Some(true), "stuck" => Some(false), _ => None });
        assert_eq!((r.muted, r.away), (s(&["stuck"]), s(&["gone"])));
        assert_eq!(serde_json::from_str::<Record>(r#"{"muted":["a"]}"#).unwrap(), Record { muted: s(&["a"]), away: vec![] }, "the file of before");
    }
    /// Minimized or behind a game nobody says that the page is gone: it only stops drawing.
    #[test]
    fn it_rests_when_nobody_draws() {
        let (tx, rx) = channel();
        let mut shared = Shared::new(State::default());
        shared.born = Instant::now() - Duration::from_secs(10);
        let e = Engine { shared: Arc::new(shared), orders: Mutex::new((0, tx)) };
        let woke = || rx.try_iter().count();
        assert!(!e.shared.watched());
        assert!(e.seen(true) && !e.seen(true));
        assert!(e.shared.watched() && woke() == 1, "one call for many pictures");
        e.shared.seen.store(e.shared.now() - 3000, Relaxed);
        assert!(!e.shared.watched());
        assert!(e.seen(true), "the test of the microphone ended meanwhile");
        assert!(e.shared.watched() && woke() == 1, "back on the screen: it is woken");
        e.seen(false);
        assert!(!e.shared.watched() && woke() == 1);
    }
    #[test]
    fn formats_and_places() {
        // 24 bits in 32, 7.1, as Windows keeps it
        let mut b = vec![0xFE, 0xFF, 8, 0, 0x00, 0xEE, 2, 0, 0, 0, 0, 0, 32, 0, 32, 0, 22, 0, 24, 0, 0x3F, 6, 0, 0];
        b.resize(40, 0);
        assert_eq!(format(&b), Some(Format { hz: 192_000, bits: 24, channels: 8, mask: 0x63F }));
        assert_eq!(places(&format(&b).unwrap()).iter().map(|p| p.1.unwrap_or(999.0) as i32).collect::<Vec<_>>(), [-30, 30, 0, 999, -140, 140, -95, 95]);
        let short = [1u8, 0, 2, 0, 0x44, 0xAC, 0, 0, 0, 0, 0, 0, 4, 0, 16, 0, 0, 0];
        assert_eq!(format(&short), Some(Format { hz: 44_100, bits: 16, channels: 2, mask: 0 }));
        assert_eq!(places(&format(&short).unwrap()).len(), 2);
        assert_eq!(["5- fifine Microphone", "USB 2- Audio", "- x", "Realtek(R) Audio"].map(plain), ["fifine Microphone", "USB 2- Audio", "- x", "Realtek(R) Audio"]);
        assert!(format(&short[..9]).is_none() && format(&[0; 18]).is_none());
        assert_eq!((kind(1, false), kind(5, true), kind(9, false), kind(10, true)), (Kind::Speakers, Kind::Headset, Kind::Screen, Kind::Microphone));
    }
    #[test]
    fn the_tone_is_soft_at_the_ends() {
        let l: Vec<f32> = (0..52_800).map(|n| wave(n as f32 / 48_000.0)).collect();
        assert!(l.iter().all(|v| v.abs() <= 0.22) && l.iter().any(|v| *v > 0.21));
        assert!(l.windows(2).all(|w| (w[1] - w[0]).abs() < 0.03), "no jump: that is a click");
        assert_eq!((wave(-0.1), wave(LONG), wave(0.0)), (0.0, 0.0, 0.0));
    }
    /// Only reads. `cargo test -p dh_devices sound_here -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn sound_here() {
        sys::keep_com();
        let (d, p) = read(&mut Open::default()).unwrap();
        d.iter().for_each(|d| println!("{} {:?} main {} calls {} {:?} {:?} mute {} | {} | {}", if d.input { "in " } else { "out" }, d.kind, d.main, d.calls, d.format, d.volume, d.mute, d.name, d.card));
        p.iter().for_each(|p| println!("{:?} {} mute {} playing {}", p.name, p.volume, p.mute, p.playing));
        assert!(d.iter().filter(|d| !d.input && d.main).count() <= 1);
        // the class of the default device is there, and nothing is asked of it
        let u: IUnknown = unsafe { CoCreateInstance(&POLICY, None, CLSCTX_ALL) }.unwrap();
        let mut x = std::ptr::null_mut();
        unsafe { u.query(&POLICY_CONFIG, &mut x).ok().unwrap() };
        drop(unsafe { IUnknown::from_raw(x) });
    }
    /// Volume, mute, default device and the shortcut, for real; everything ends as it was.
    #[test]
    #[ignore]
    fn vm_volumes_defaults_and_silence() {
        sys::only_in_vm();
        let e = Engine::start(&Context::default());
        let run = |o: Order| {
            let n = e.send(o);
            let end = Instant::now() + Duration::from_secs(5);
            while e.state().done < n && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
            }
            let s = e.state();
            assert!(s.done >= n && s.failed.is_none(), "{:?}", s.failed);
            s
        };
        e.seen(true);
        let first = run(Order::Listen(None));
        println!("{:#?}", first.devices);
        let out = first.devices.iter().find(|d| !d.input).expect("the machine needs a sound device: qemu -device intel-hda -device hda-duplex").clone();
        let find = |s: &State, id: &str| s.devices.iter().find(|d| d.id == id).unwrap().clone();
        assert!((find(&run(Order::Volume(out.id.clone(), 0.37)), &out.id).volume.unwrap() - 0.37).abs() < 0.01);
        assert!(find(&run(Order::Mute(out.id.clone(), true)), &out.id).mute);
        assert!(!find(&run(Order::Mute(out.id.clone(), false)), &out.id).mute);
        run(Order::Volume(out.id.clone(), out.volume.unwrap()));
        run(Order::Mute(out.id.clone(), out.mute));
        // with one device only it stays the same one, but the class answers
        for d in first.devices.iter().filter(|d| !d.input) {
            assert!(find(&run(Order::Prefer { id: d.id.clone(), calls: false }), &d.id).main);
            assert!(find(&run(Order::Prefer { id: d.id.clone(), calls: true }), &d.id).calls);
        }
        run(Order::Prefer { id: out.id.clone(), calls: false });
        run(Order::Prefer { id: out.id.clone(), calls: true });
        if let Some(mic) = first.devices.iter().find(|d| d.input) {
            run(Order::Mute(mic.id.clone(), false));
            let s = run(Order::Silence { sign: Some(Lang::Pt) });
            assert!(s.devices.iter().filter(|d| d.input).all(|d| d.mute) && !s.muted_by_us.is_empty());
            assert_eq!(settings::load::<Record>(RECORD).muted, s.muted_by_us);
            let s = run(Order::Silence { sign: Some(Lang::En) });
            assert!(!find(&s, &mic.id).mute && s.muted_by_us.is_empty());
            // the end of the program with it muted
            let s = run(Order::Silence { sign: None });
            give_back(&s.muted_by_us, &s.away);
            assert!(!find(&run(Order::Listen(None)), &mic.id).mute);
            assert!(settings::load::<Record>(RECORD).muted.is_empty());
        }
        // the tone plays to its end, also in a machine that nobody hears
        let bad: Arc<Mutex<Option<String>>> = Arc::default();
        let mut t = Tone::default();
        t.play(&Context::default(), &out.id, 0, bad.clone());
        assert_eq!(t.now(), Some((out.id.clone(), 0)));
        std::thread::sleep(Duration::from_secs(4));
        assert_eq!((t.now(), lock(&bad).clone()), (None, None));
        std::thread::sleep(Duration::from_secs(2)); // the last sign goes away
    }
}
