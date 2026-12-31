//! Ultra Low Latency: settings that only stay while playing. Everything lasting goes through the shared journal under an
//! `ultra:` name, so it is given back when it is turned off, when DarkHub closes, and by the next start after a crash.
use crate::catalog::{LAYERS, Want, one_die_rests};
use crate::engine::{Engine, Setting, Val, engine};
use crate::{apps, dns, maint, win};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::collections::VecDeque;
use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::{Duration, Instant};
use windows::Win32::NetworkManagement::IpHelper::{ICMP_ECHO_REPLY, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho};
use windows::Win32::System::Threading::{HIGH_PRIORITY_CLASS, PROCESS_CREATION_FLAGS, PROCESS_TERMINATE, TerminateProcess};
use windows::Win32::UI::WindowsAndMessaging::MB_ICONWARNING;

/// Id, part of the stable preset, needs the game chosen.
pub const TWEAKS: [(&str, bool, bool); 10] = [
    ("powerPlanHigh", true, false),
    ("processPriorityHigh", true, true),
    ("disableMouseAcceleration", true, false),
    ("timerResolution05", false, false),
    ("disableFullscreenOptimizations", false, true),
    ("gpuHighPerformance", false, true),
    ("qosForExe", false, true),
    ("tcpStack", false, false),
    ("dnsCloudflare", false, false),
    ("killBackground", false, false),
];

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Config {
    pub auto: bool,
    pub advanced: bool,
    pub hotkey: String,
    pub game: String,
    pub ping_host: String,
    pub widget: bool,
    pub shield: bool,
    pub shield_delta: u32,
    pub shield_min: u32,
    pub shield_beep: bool,
    pub clean_minutes: u32,
    pub clean_in_game: bool,
    pub tweaks: Vec<String>,
    /// Settings of the Electron edition were already read.
    pub imported: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self { auto: false, advanced: false, hotkey: String::new(), game: String::new(), ping_host: "1.1.1.1".into(), widget: false, shield: false, shield_delta: 30, shield_min: 80, shield_beep: true, clean_minutes: 0, clean_in_game: false, tweaks: preset(), imported: false }
    }
}

pub fn preset() -> Vec<String> {
    TWEAKS.iter().filter(|t| t.1).map(|t| t.0.into()).collect()
}

impl Config {
    fn checked(mut self) -> Self {
        self.shield_delta = self.shield_delta.clamp(5, 300);
        self.shield_min = self.shield_min.clamp(10, 500);
        self.clean_minutes = self.clean_minutes.min(240);
        self.tweaks.retain(|t| TWEAKS.iter().any(|x| x.0 == t));
        if !valid_host(&self.ping_host) {
            self.ping_host = "1.1.1.1".into();
        }
        if !self.hotkey.is_empty() && parse_hotkey(&self.hotkey).is_none() {
            self.hotkey.clear();
        }
        self
    }
    /// What will be applied: the stable preset until the person chooses one by one.
    pub fn chosen(&self) -> Vec<String> {
        if self.advanced { self.tweaks.clone() } else { preset() }
    }
    /// `latency.json` of the Electron edition.
    fn from_electron(v: &serde_json::Value) -> Self {
        let d = Self::default();
        let (b, n) = (|k: &str| v[k] == true, |k: &str, d: u32| v[k].as_u64().map_or(d, |x| x.min(1000) as u32));
        let s = |k: &str, d: &str| v[k].as_str().unwrap_or(d).trim().to_string();
        let tweaks = match &v["tweaks"] {
            serde_json::Value::Object(m) => TWEAKS.iter().filter(|t| m.get(t.0).map_or(t.1, |x| x == true)).map(|t| t.0.into()).collect(),
            _ => preset(),
        };
        // automatic mode is not carried over: the Electron edition may still be installed and doing it
        Self { hotkey: s("hotkey", &d.hotkey), game: s("gameExePath", ""), ping_host: s("pingHost", &d.ping_host), widget: b("overlayEnabled"), shield: b("shieldEnabled"), shield_delta: n("shieldDeltaMs", 30), shield_min: n("shieldMinMs", 80), shield_beep: v["shieldBeep"] != false, clean_minutes: n("smartCleanMinutes", 0), clean_in_game: b("smartCleanDuringGaming"), advanced: tweaks != d.tweaks, tweaks, ..d }.checked()
    }
}

pub fn valid_host(h: &str) -> bool {
    !h.is_empty() && h.len() <= 253 && !h.starts_with(['-', '.']) && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

/// "Ctrl+Shift+F1" as RegisterHotKey wants it: modifiers and key. A key alone is only allowed for F1 to F24.
pub fn parse_hotkey(s: &str) -> Option<(u32, u32)> {
    let mut mods = 0;
    let mut key = None;
    for p in s.split('+').map(str::trim) {
        match p.to_ascii_lowercase().as_str() {
            "alt" => mods |= 1,
            "ctrl" | "control" | "commandorcontrol" => mods |= 2,
            "shift" => mods |= 4,
            "win" | "super" | "meta" => mods |= 8,
            k if key.is_none() => {
                let f = k.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n)).map(|n| 0x6f + n);
                key = Some(match (f, k.as_bytes()) {
                    (Some(f), _) => f,
                    (None, [c]) if c.is_ascii_alphanumeric() => u32::from(c.to_ascii_uppercase()),
                    _ => return None,
                });
            }
            _ => return None,
        }
    }
    key.filter(|k| mods != 0 || *k >= 0x70).map(|k| (mods, k))
}

#[derive(Clone, PartialEq, Debug)]
pub enum Step {
    Ok,
    /// Works, with a limit explained by `ull.page.reason.<key>`.
    Limited(&'static str),
    /// Will be applied when the game opens.
    Waiting,
    /// Only counts once a game is chosen.
    NeedsGame,
    Failed(String),
}

fn owner(id: &str) -> String {
    format!("{}{id}", crate::engine::TEMPORARY)
}

/// What the lasting tweaks need to know about this moment.
pub struct Here {
    /// The active plan already belongs to the high performance family (Ultimate, the DarkOS plan...): changing it would be a step down.
    pub fast_plan: bool,
    /// The processor rests one of its two dies during a game, and a high performance plan would wake it (`one_die_rests`).
    pub rests: bool,
    pub nic: Option<String>,
    /// The connection has IPv6 DNS servers.
    pub six: bool,
    /// The DNS servers of Cloudflare answer from here.
    pub cloudflare: bool,
}

pub(crate) fn sz(s: &str) -> Val {
    Val::Reg { kind: 1, data: format!("{s}\0").encode_utf16().flat_map(u16::to_le_bytes).collect() }
}

/// Adds the flag that turns off full-screen optimizations, keeping the user's other compatibility flags.
fn layers(now: &str) -> String {
    const FLAG: &str = "DISABLEDXMAXIMIZEDWINDOWEDMODE";
    let mut f = vec!["~"];
    f.extend(now.split_whitespace().filter(|x| *x != "~" && *x != FLAG));
    f.push(FLAG);
    f.join(" ")
}

fn wants(id: &str, exe: &str, here: &Here) -> Result<Vec<Want>, String> {
    let set = |key: &str, name: &str, to| Want { on: Setting::Reg { key: key.into(), name: name.into() }, to, usual: None };
    let piece = |p: String, to: &str| Want { on: Setting::Piece(p), to: Val::Text(to.into()), usual: None };
    let nic = || here.nic.clone().ok_or("no network adapter in use");
    Ok(match id {
        "powerPlanHigh" if here.fast_plan => vec![],
        "powerPlanHigh" => vec![piece("power".into(), "high")],
        "disableMouseAcceleration" => ["MouseSpeed", "MouseThreshold1", "MouseThreshold2"].map(|n| set(win::MOUSE, n, sz("0"))).into(),
        "disableFullscreenOptimizations" => vec![set(LAYERS, exe, sz(&layers(&win::text(LAYERS, exe).unwrap_or_default())))],
        "gpuHighPerformance" => vec![apps::gpu_want(exe, 2)],
        "qosForExe" => {
            let h: String = Sha1::digest(exe.as_bytes()).iter().take(5).map(|b| format!("{b:02x}")).collect();
            vec![piece(format!("qos:DarkHub-ULLM-{h}"), exe)]
        }
        "dnsCloudflare" if !here.cloudflare => return Err("the server does not answer".into()),
        "dnsCloudflare" => vec![dns::want(&nic()?, &["1.1.1.1", "1.0.0.1"], here.six)],
        "tcpStack" => [("timestamps", "disabled"), ("ecncapability", "disabled"), ("rss", "enabled"), ("rsc", "disabled"), ("maxsynretransmissions", "2"), ("fastopen", "enabled")].map(|(n, v)| piece(format!("tcp:{n}"), v)).into(),
        _ => return Err("unknown".into()),
    })
}

/// Applies the lasting ones. Each stands alone: one that fails is undone and does not stop the others.
fn apply(e: &Engine, chosen: &[String], exe: &str, here: &Here) -> Vec<(String, Step)> {
    chosen.iter().filter(|id| !matches!(id.as_str(), "timerResolution05" | "processPriorityHigh" | "killBackground")).map(|id| {
        let own = owner(id);
        let needs_game = TWEAKS.iter().any(|t| t.0 == id && t.2);
        if needs_game && exe.is_empty() {
            return (id.clone(), Step::NeedsGame);
        }
        let r = if e.holds(&own) {
            // its original value still waits to be given back: applying again would record the changed one as original
            Err("previous-restore-pending".into())
        } else if id == "powerPlanHigh" && here.rests {
            return (id.clone(), Step::Limited("two-dies"));
        } else {
            wants(id, exe, here).and_then(|w| if w.is_empty() { Ok(()) } else { e.apply_as(&own, w).map(drop) })
        };
        if r.is_ok() && id == "disableMouseAcceleration" {
            let _ = e.sys.live("mouse"); // the values are set; at worst they count from the next sign-in
        }
        (id.clone(), r.map_or_else(Step::Failed, |()| Step::Ok))
    }).collect()
}

/// Gives everything back; returns what could not be, which stays recorded for another try.
fn restore(e: &Engine) -> Vec<(String, String)> {
    let mut failed = vec![];
    for own in e.owners(crate::engine::TEMPORARY).into_iter().rev() {
        let id = own[crate::engine::TEMPORARY.len()..].to_string();
        match e.undo(&own) {
            Ok(o) => failed.extend(o.failed.into_iter().map(|f| (id.clone(), f.1))),
            Err(why) => failed.push((id.clone(), why)),
        }
        if id == "disableMouseAcceleration" {
            let _ = e.sys.live("mouse");
        }
    }
    failed
}

/// Programs that can be closed and come back by themselves when needed.
fn close_background() -> Step {
    const NAMES: [&str; 6] = ["onedrive.exe", "gamebar.exe", "xboxappservices.exe", "searchapp.exe", "searchhost.exe", "cortana.exe"];
    let mut failed = vec![];
    for (pid, name) in processes() {
        if NAMES.contains(&name.as_str())
            && let Err(e) = maint::Process::open(pid, PROCESS_TERMINATE).and_then(|h| unsafe { TerminateProcess(h.0, 0) }.map_err(|e| e.message()))
        {
            failed.push(format!("{name}: {e}"));
        }
    }
    if failed.is_empty() { Step::Ok } else { Step::Failed(failed.join("; ")) }
}

fn processes() -> Vec<(u32, String)> {
    let mut s = sysinfo::System::new();
    s.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::nothing());
    s.processes().iter().map(|(p, x)| (p.as_u32(), x.name().to_string_lossy().to_lowercase())).collect()
}

/// The game by file name: launchers often start it from another folder or through a link.
fn find_game(exe: &str) -> Option<(u32, String)> {
    let name = Path::new(exe).file_name()?.to_string_lossy().to_lowercase();
    processes().into_iter().find(|p| p.1 == name)
}

/// Round trip in milliseconds, `None` without an answer in 1.2 s.
pub fn ping(host: &str) -> Option<u32> {
    let ip = host.parse::<Ipv4Addr>().ok().or_else(|| (host, 0).to_socket_addrs().ok()?.find_map(|a| if let SocketAddr::V4(a) = a { Some(*a.ip()) } else { None }))?;
    unsafe {
        let h = IcmpCreateFile().ok()?;
        let data = [0x44u8; 32];
        let mut reply = [0u64; 32];
        let n = IcmpSendEcho(h, u32::from_ne_bytes(ip.octets()), data.as_ptr().cast(), data.len() as u16, None, reply.as_mut_ptr().cast(), size_of_val(&reply) as u32, 1200);
        let _ = IcmpCloseHandle(h);
        let r = &*reply.as_ptr().cast::<ICMP_ECHO_REPLY>();
        (n > 0 && r.Status == 0).then_some(r.RoundTripTime)
    }
}

/// Is this ping a sudden peak over the usual one (the median of the last minutes)?
fn peak(past: &VecDeque<u32>, now: u32, delta: u32, min: u32) -> bool {
    let mut v: Vec<u32> = past.iter().copied().collect();
    v.sort_unstable();
    v.len() >= 5 && now >= min && now >= v[v.len() / 2] + delta
}

#[derive(Default, Clone)]
pub struct State {
    pub on: bool,
    pub busy: bool,
    pub game: Option<(u32, String)>,
    pub steps: Vec<(String, Step)>,
    /// What an earlier turn-off could not give back.
    pub pending: Vec<(String, String)>,
    pub ping: Option<u32>,
    pub timer: Option<f64>,
    /// Last peak seen by the shield.
    pub alert: Option<Instant>,
    pub hotkey_taken: bool,
    /// Result of "Boost now": DNS cache cleared, programs trimmed (`None` while playing).
    pub boost: Option<(bool, Option<usize>)>,
    pub applied: Vec<String>,
    /// The game it was turned on for.
    pub applied_game: String,
}

pub enum Order {
    On,
    /// From the user (true) or from automatic mode.
    Off(bool),
    Toggle,
    Restore,
    Boost,
    /// First thing after the app opens: gives back what a crash left behind.
    Recover,
    Close(mpsc::Sender<()>),
}

pub struct Guard {
    pub config: Mutex<Config>,
    pub state: Mutex<State>,
    orders: Mutex<mpsc::Sender<Order>>,
    /// Someone is looking at the ping.
    pub watched: std::sync::atomic::AtomicBool,
}

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Without a window: undoes what is still changed and waits for it.
pub fn give_back(limit: Duration) {
    let (tx, rx) = mpsc::channel();
    guard().order(Order::Recover);
    guard().order(Order::Close(tx));
    let _ = rx.recv_timeout(limit);
}

pub fn guard() -> &'static Guard {
    static GUARD: LazyLock<Guard> = LazyLock::new(|| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            while catch_unwind(AssertUnwindSafe(|| run(&rx))).is_err() {
                // a mistake in one order does not end the others: what is still changed shows, with the way to give it back
                let held = catch_unwind(|| engine().owners(crate::engine::TEMPORARY)).unwrap_or_default();
                let mut s = lock(&guard().state);
                (s.on, s.busy) = (false, false);
                s.steps.clear();
                s.applied.clear();
                s.pending = held.iter().map(|o| (o[crate::engine::TEMPORARY.len()..].to_string(), "DarkHub failed".into())).collect();
            }
        });
        std::thread::spawn(pings);
        let mut c: Config = dh_core::settings::load::<Config>("latency").checked();
        if !c.imported {
            if let Some(v) = std::fs::read(dh_core::settings::electron_dir().join("latency.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
                c = Config::from_electron(&v);
            }
            c.imported = true;
        }
        Guard { config: Mutex::new(c), state: Mutex::default(), orders: Mutex::new(tx), watched: false.into() }
    });
    &GUARD
}

impl Guard {
    pub fn order(&self, o: Order) {
        if !matches!(o, Order::Close(_)) {
            lock(&self.state).busy = true;
        }
        let _ = lock(&self.orders).send(o); // the thread lives as long as the app
    }
    pub fn set(&self, c: Config) -> Result<(), String> {
        let c = c.checked();
        *lock(&self.config) = c.clone();
        crate::widget::refresh();
        dh_core::settings::save("latency", &c).map_err(|e| e.to_string())
    }
}

/// Texts for what is said outside the window.
fn words() -> dh_core::i18n::I18n {
    dh_core::i18n::I18n::new(dh_core::settings::lang())
}

/// Measures only while someone looks at it.
fn pings() {
    let mut past = VecDeque::new();
    let (mut lost, mut told) = (0, None::<Instant>);
    loop {
        std::thread::sleep(Duration::from_secs(2));
        let g = guard();
        let c = lock(&g.config).clone();
        if !(c.widget || c.shield || g.watched.load(std::sync::atomic::Ordering::Relaxed)) {
            past.clear();
            lock(&g.state).ping = None;
            continue;
        }
        let p = ping(&c.ping_host);
        lost = if p.is_none() { lost + 1 } else { 0 };
        // three in a row without an answer, on a server that was answering, is worse than any peak
        let alert = c.shield && p.map_or(lost == 3 && past.len() >= 5, |p| peak(&past, p, c.shield_delta, c.shield_min));
        if alert && told.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
            told = Some(Instant::now());
            let t = words();
            let body = p.map_or(t.tx("O servidor parou de responder.", "The server stopped answering.").to_string(), |p| format!("{p} ms ({})", c.ping_host));
            dh_core::sys::notify(t.tx("O ping subiu", "The ping rose"), &body, true);
        }
        if let Some(p) = p {
            past.push_back(p);
            if past.len() > 60 {
                past.pop_front();
            }
        }
        let mut s = lock(&g.state);
        s.ping = p;
        if alert {
            s.alert = Some(Instant::now());
            if c.shield_beep {
                let _ = unsafe { windows::Win32::System::Diagnostics::Debug::MessageBeep(MB_ICONWARNING) };
            }
        }
    }
}

/// The game given high priority, and the priority it had.
type Boosted = Option<(u32, String, u32)>;
const BOOSTED: &str = "latency-game";

/// The one thread that changes things, so two requests never mix.
fn run(rx: &mpsc::Receiver<Order>) {
    struct Now {
        boosted: Option<(u32, String, PROCESS_CREATION_FLAGS)>,
        /// Turned off by hand during the game: automatic mode waits for the next one.
        hold: bool,
        manual: bool,
    }
    let g = guard();
    let mut n = Now { boosted: None, hold: false, manual: false };
    // nothing happens by itself before the app sends its first order: pictures and tests only look
    let mut opened = false;
    let mut cleaned = Instant::now();
    let on = |n: &mut Now, manual: bool| {
        let c = lock(&g.config).clone();
        let chosen = c.chosen();
        let exe = if apps::valid_exe(&c.game) { c.game.clone() } else { String::new() };
        let nic = win::primary_nic().map(|n| n.0);
        let here = Here { fast_plan: win::active_plan().ok().and_then(|p| win::plan_personality(&p)) == Some(1), rests: win::text(r"HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString").is_some_and(|c| one_die_rests(&c)), nic: nic.clone(), six: nic.is_some_and(|n| !win::dns_servers6(&n).is_empty()), cloudflare: chosen.iter().any(|c| c == "dnsCloudflare") && dns::alive(["1.1.1.1", "1.0.0.1"]) };
        let mut steps = apply(engine(), &chosen, &exe, &here);
        if chosen.iter().any(|t| t == "timerResolution05") {
            let global = win::dword(r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\kernel", "GlobalTimerResolutionRequests") == Some(1);
            steps.push(("timerResolution05".into(), match win::timer(true) {
                Err(e) => Step::Failed(e),
                Ok(()) if global => Step::Ok,
                Ok(()) => Step::Limited("timer-own-process"),
            }));
        }
        if chosen.iter().any(|t| t == "killBackground") {
            steps.push(("killBackground".into(), close_background()));
        }
        if chosen.iter().any(|t| t == "processPriorityHigh") {
            steps.push(("processPriorityHigh".into(), if exe.is_empty() { Step::NeedsGame } else { Step::Waiting }));
        }
        n.manual = manual;
        let mut s = lock(&g.state);
        s.on = true;
        s.steps = steps;
        s.applied = chosen;
        s.applied_game = c.game;
    };
    let off = |n: &mut Now| {
        let mut pending = restore(engine());
        let _ = win::timer(false);
        // the file is for the game still open after DarkHub was killed
        if let Some((pid, name, was)) = n.boosted.take().or_else(|| dh_core::settings::load::<Boosted>(BOOSTED).map(|b| (b.0, b.1, PROCESS_CREATION_FLAGS(b.2))))
            && let Err(e) = apps::set_priority(pid, &name, was)
            && find_game(&name).is_some_and(|g| g.0 == pid)
        {
            pending.push(("processPriorityHigh".into(), e));
        }
        let _ = dh_core::settings::save(BOOSTED, &Boosted::None);
        let mut s = lock(&g.state);
        s.on = false;
        s.steps.clear();
        s.applied.clear();
        s.pending = pending;
    };
    loop {
        let o = rx.recv_timeout(Duration::from_secs(2));
        opened |= o.is_ok();
        let is_on = lock(&g.state).on;
        match o {
            Ok(Order::On) => {
                // another choice while it is on: first back to the original, then the new one
                if is_on {
                    off(&mut n);
                }
                n.hold = false;
                on(&mut n, true);
            }
            Ok(Order::Off(user)) => {
                n.hold = user;
                off(&mut n);
            }
            Ok(Order::Toggle) if is_on => {
                n.hold = true;
                off(&mut n);
                let t = words();
                dh_core::sys::notify("Ultra Low Latency", t.tx("Desligado pelo atalho.", "Turned off by the shortcut."), false);
            }
            Ok(Order::Toggle) => {
                n.hold = false;
                on(&mut n, true);
                let t = words();
                dh_core::sys::notify("Ultra Low Latency", t.tx("Ligado pelo atalho.", "Turned on by the shortcut."), false);
            }
            Ok(Order::Restore | Order::Recover) if !is_on => off(&mut n),
            Ok(Order::Restore | Order::Recover) => {}
            Ok(Order::Boost) => {
                let playing = lock(&g.state).game.is_some();
                let r = (maint::flush_dns().is_ok(), (!playing).then(|| maint::trim_ram(100 << 20, &[]).done));
                lock(&g.state).boost = Some(r);
            }
            Ok(Order::Close(done)) => {
                if is_on {
                    off(&mut n);
                }
                let _ = done.send(());
                return; // the app is closing: with the game open, automatic mode would turn it on again
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        let c = lock(&g.config).clone();
        let is_on = lock(&g.state).on;
        let game = if !c.game.is_empty() && (c.auto || is_on) { find_game(&c.game) } else { None };
        if game.is_none() {
            n.hold = false;
        }
        if opened && c.auto && !n.hold && !is_on && game.is_some() {
            on(&mut n, false);
        } else if c.auto && is_on && !n.manual && game.is_none() {
            off(&mut n);
        }
        // the priority follows the game: opened later, or opened again
        if is_on && let Some((pid, name)) = &game && n.boosted.as_ref().is_none_or(|b| b.0 != *pid) {
            // only this thread changes the steps; the page reads them on every frame and must not wait for the work
            let waiting = lock(&g.state).steps.iter().position(|s| s.0 == "processPriorityHigh" && s.1 == Step::Waiting);
            if let Some(at) = waiting {
                // an anti-cheat may take a changed priority for tampering, as in the library of games
                let step = if Path::new(&c.game).parent().is_some_and(crate::anticheat::near) {
                    Step::Limited("anticheat")
                } else {
                    match apps::set_priority(*pid, name, HIGH_PRIORITY_CLASS) {
                        Ok(was) => {
                            let _ = dh_core::settings::save(BOOSTED, &Boosted::Some((*pid, name.clone(), was.0)));
                            n.boosted = Some((*pid, name.clone(), was));
                            Step::Ok
                        }
                        Err(e) => Step::Failed(e),
                    }
                };
                lock(&g.state).steps[at].1 = step;
            }
        } else if is_on && game.is_none() {
            // the next time it opens is a new try, after a failure too
            n.boosted = None;
            for s in lock(&g.state).steps.iter_mut().filter(|s| s.0 == "processPriorityHigh" && s.1 != Step::NeedsGame) {
                s.1 = Step::Waiting;
            }
        }
        if c.clean_minutes == 0 || !opened {
            cleaned = Instant::now();
        } else if cleaned.elapsed() >= Duration::from_secs(u64::from(c.clean_minutes) * 60) && (game.is_none() || c.clean_in_game) {
            maint::trim_ram(100 << 20, &game.as_ref().map(|g| g.0).into_iter().collect::<Vec<_>>());
            cleaned = Instant::now();
        }
        let timer = win::timer_ms();
        let mut s = lock(&g.state);
        s.game = game;
        s.timer = timer;
        s.busy = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::tests::{Dir, Fake};

    #[test]
    fn hotkeys_and_hosts() {
        assert_eq!(parse_hotkey("Ctrl+F1"), Some((2, 0x70)));
        assert_eq!(parse_hotkey("ctrl + shift + k"), Some((6, 0x4b)));
        assert_eq!(parse_hotkey("F9"), Some((0, 0x78)));
        for bad in ["", "K", "Ctrl", "Ctrl+", "Ctrl+A+B", "Ctrl+Enter", "F25"] {
            assert_eq!(parse_hotkey(bad), None, "{bad}");
        }
        assert!(valid_host("1.1.1.1") && valid_host("google.com") && !valid_host("-t") && !valid_host("a b") && !valid_host(""));
    }

    /// Nothing begins after the last order: with the game open, automatic mode would turn it all on again while the app closes.
    #[test]
    fn closing_is_the_end() {
        let ((tx, rx), (done, closed)) = (mpsc::channel(), mpsc::channel());
        tx.send(Order::Close(done)).unwrap();
        let work = std::thread::spawn(move || run(&rx));
        closed.recv_timeout(Duration::from_secs(10)).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        assert!(work.is_finished());
        drop(tx);
    }

    #[test]
    fn reads_the_electron_settings() {
        let c = Config::from_electron(&serde_json::json!({"auto": true, "hotkey": "Ctrl+Shift+F2", "gameExePath": r"C:\g\a.exe", "pingHost": "-x", "shieldDeltaMs": 9999, "overlayEnabled": true, "tweaks": {"powerPlanHigh": false, "tcpStack": true, "evil": true}}));
        assert!(!c.auto && c.widget && c.advanced);
        assert_eq!((c.hotkey.as_str(), c.ping_host.as_str(), c.shield_delta), ("Ctrl+Shift+F2", "1.1.1.1", 300));
        assert_eq!(c.tweaks, ["processPriorityHigh", "disableMouseAcceleration", "tcpStack"]);
        assert_eq!(Config::from_electron(&serde_json::json!({})), Config::default());
    }

    #[test]
    fn peaks() {
        let past: VecDeque<u32> = [20, 21, 19, 300, 20, 22].into();
        assert!(peak(&past, 90, 30, 80) && !peak(&past, 45, 10, 80) && !peak(&past, 90, 100, 80));
        assert!(!peak(&VecDeque::from([20]), 500, 30, 80), "too early to know what is usual");
    }

    #[test]
    fn compatibility_flags_are_kept() {
        assert_eq!(layers(""), "~ DISABLEDXMAXIMIZEDWINDOWEDMODE");
        assert_eq!(layers("~ RUNASADMIN DISABLEDXMAXIMIZEDWINDOWEDMODE HIGHDPIAWARE"), "~ RUNASADMIN HIGHDPIAWARE DISABLEDXMAXIMIZEDWINDOWEDMODE");
    }

    /// Everything on, then off, on a pretend Windows; in the second round the app dies and the next start gives it back.
    #[test]
    fn everything_comes_back() {
        let dir = Dir::new("ultra");
        let f = Fake::new(26100);
        let exe = r"C:\Games\game.exe";
        let here = Here { fast_plan: false, rests: false, nic: Some("{11111111-2222-3333-4444-555555555555}".into()), six: true, cloudflare: true };
        {
            let mut w = f.w.lock().unwrap();
            for (k, v) in [("power", "a1841308-3541-4fab-bc81-f71556f20b4a"), ("dns:{11111111-2222-3333-4444-555555555555}", "auto"), ("tcp:timestamps", "allowed"), ("tcp:ecncapability", "enabled"), ("tcp:rss", "enabled"), ("tcp:rsc", "enabled"), ("tcp:maxsynretransmissions", "4"), ("tcp:fastopen", "disabled")] {
                w.pieces.insert(k.into(), v.into());
            }
            for w2 in wants("qosForExe", exe, &here).unwrap() {
                w.pieces.insert(w2.on.to_string(), String::new());
            }
        }
        // one mouse value exists, the others do not
        f.put(win::MOUSE, "MouseSpeed", sz("1"));
        let before = f.w.lock().unwrap().clone();
        let all: Vec<String> = TWEAKS.iter().map(|t| t.0.into()).collect();
        for crash in [false, true] {
            let mut e = dir.engine(&f);
            let steps = apply(&e, &all, exe, &here);
            assert_eq!(steps.len(), 7);
            assert!(steps.iter().all(|s| s.1 == Step::Ok), "{steps:?}");
            assert_ne!(*f.w.lock().unwrap(), before);
            assert!(apply(&e, &all, exe, &here).iter().all(|s| s.1 == Step::Failed("previous-restore-pending".into())), "never records a changed value as the original");
            if crash {
                e = dir.engine(&f);
            }
            assert_eq!(restore(&e), []);
            assert_eq!(*f.w.lock().unwrap(), before);
        }
        // a provider that blocks Cloudflare: the DNS stays, and the rest goes on
        let e = dir.engine(&f);
        let s = apply(&e, &["dnsCloudflare".into(), "disableMouseAcceleration".into()], "", &Here { cloudflare: false, ..here });
        assert_eq!((&s[0].1, &s[1].1), (&Step::Failed("the server does not answer".into()), &Step::Ok));
        assert_eq!(restore(&e), []);
        // the plan is fast already and no game was chosen
        let e = dir.engine(&f);
        let s = apply(&e, &["powerPlanHigh".into(), "gpuHighPerformance".into()], "", &Here { fast_plan: true, rests: false, nic: None, six: false, cloudflare: true });
        assert_eq!((&s[0].1, &s[1].1), (&Step::Ok, &Step::NeedsGame));
        assert!(e.applied().is_empty());
        // a Ryzen of two dies does better in Balanced: the plan stays, and the page says why
        let s = apply(&e, &["powerPlanHigh".into()], "", &Here { fast_plan: false, rests: true, nic: None, six: false, cloudflare: true });
        assert_eq!((&s[0].1, e.applied().len()), (&Step::Limited("two-dies"), 0));
    }

    /// What could not be given back stays recorded and works on the next try.
    #[test]
    fn a_failed_restore_is_kept() {
        let dir = Dir::new("ultra-fail");
        let f = Fake::new(26100);
        let before = f.w.lock().unwrap().clone();
        let e = dir.engine(&f);
        let here = Here { fast_plan: true, rests: false, nic: None, six: false, cloudflare: true };
        apply(&e, &["disableMouseAcceleration".into()], "", &here);
        *f.writes_left.lock().unwrap() = 1;
        let failed = restore(&e);
        assert_eq!(failed.len(), 2, "{failed:?}");
        *f.writes_left.lock().unwrap() = usize::MAX;
        assert_eq!(restore(&dir.engine(&f)), []);
        assert_eq!(*f.w.lock().unwrap(), before);
    }

    /// Everything on, DarkHub killed, and given back by the next start. `DH_STEP=on` ends with it on, as a killed DarkHub leaves it;
    /// restart the VM, then `DH_STEP=back`. Without a step both come one after the other. `DH_GAME`: the .exe of a program.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_ultra_killed_and_back() {
        dh_core::sys::only_in_vm();
        let (e, step) = (crate::vm::engine(), std::env::var("DH_STEP").unwrap_or_default());
        let exe = std::env::var("DH_GAME").unwrap_or_else(|_| r"C:\Windows\notepad.exe".into());
        let file = Path::new(crate::vm::PLACE).join("ultra-before.json");
        let nic = win::primary_nic().map(|n| n.0);
        let here = Here { fast_plan: false, rests: false, six: nic.as_ref().is_some_and(|n| !win::dns_servers6(n).is_empty()), nic, cloudflare: true };
        let all: Vec<String> = TWEAKS.iter().map(|t| t.0.to_string()).filter(|t| t != "killBackground").collect();
        let look = || -> Vec<String> { all.iter().flat_map(|id| wants(id, &exe, &here).unwrap_or_default()).map(|w| format!("{}: {}", w.on, crate::vm::outside(&w.on))).collect() };
        if step != "back" {
            assert!(e.owners(crate::engine::TEMPORARY).is_empty(), "left from another run");
            let before = look();
            std::fs::write(&file, serde_json::to_vec(&before).unwrap()).unwrap();
            let steps = apply(&e, &all, &exe, &here);
            println!("{steps:#?}");
            assert!(steps.iter().all(|s| s.1 == Step::Ok) && look() != before);
            // a second time never takes the changed values for the first ones
            assert!(apply(&e, &all, &exe, &here).iter().all(|s| matches!(&s.1, Step::Failed(w) if w == "previous-restore-pending")));
        }
        if step != "on" {
            assert_eq!(restore(&e), []);
            let before: Vec<String> = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            assert_eq!(look(), before);
            assert!(e.owners(crate::engine::TEMPORARY).is_empty());
        }
    }

    #[test]
    fn measures_this_pc() {
        println!("ping {:?}, timer {:?}, plan {:?}, nic {:?}", ping("1.1.1.1"), win::timer_ms(), win::active_plan().ok().and_then(|p| win::plan_personality(&p)), win::primary_nic());
        assert!(ping("127.0.0.1").is_some_and(|p| p < 5));
        assert_eq!(ping("nao-existe.invalid"), None);
        assert!(find_game(&std::env::current_exe().unwrap().display().to_string()).is_some());
    }
}
