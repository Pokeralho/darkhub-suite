//! Downloads in pieces over several connections: queue, resume, speed limits, hours and SHA-256.
use crate::{Say, lock, say};
use dh_core::theme::{self, P, part};
use dh_core::ui::{self, Job};
use dh_core::{Cx, i18n::I18n, settings, sys, web};
use eframe::egui::{self, Color32, DragValue, RichText, Sense, TextEdit, Ui, pos2, vec2};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::os::windows::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const MB: u64 = 1 << 20;
/// While something comes in, the page shows how far it is this often.
const MOVES: Duration = Duration::from_millis(250);
/// How often the progress is written. What came in after that is asked again when the PC goes down.
const SAVES: Duration = Duration::from_secs(5);

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Settings {
    download_dir: PathBuf,
    max_concurrent: usize,
    /// 0: by the size of the file.
    default_connections: usize,
    max_connections: usize,
    #[serde(rename = "globalSpeedLimitKBps")]
    limit_kb: u64,
    retries: u32,
    organize_by_category: bool,
    schedule: Schedule,
}
impl Default for Settings {
    fn default() -> Self {
        Self { download_dir: crate::home().join(r"Downloads\DarkHub"), max_concurrent: 3, default_connections: 0, max_connections: 32, limit_kb: 0, retries: 5, organize_by_category: false, schedule: Schedule::default() }
    }
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Schedule {
    enabled: bool,
    start: String,
    stop: String,
}
impl Default for Schedule {
    fn default() -> Self {
        Self { enabled: false, start: "01:00".into(), stop: "07:00".into() }
    }
}

#[derive(Clone, Copy, PartialEq, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum St {
    #[default]
    Queued,
    Downloading,
    Paused,
    Completed,
    Error,
    Canceled,
}
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
struct Piece {
    start: u64,
    /// Not included.
    end: u64,
    done: u64,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Item {
    id: u64,
    url: String,
    name: String,
    /// Chosen by the user: the server's suggestion does not replace it.
    locked: bool,
    file: Option<PathBuf>,
    size: u64,
    resumable: bool,
    connections: usize,
    limit_kb: u64,
    sha256: String,
    referer: String,
    status: St,
    error: Option<Say>,
    pieces: Vec<Piece>,
    /// Bytes on disk when there are no pieces (size unknown, or finished).
    got: u64,
    etag: String,
    /// Only in lists of before: stopped by the hours, and not by the person.
    by_schedule: bool,
    /// A web page came where a file was expected: a login, or a page with the real button.
    page: bool,
    #[serde(skip)]
    speed: f64,
}
impl Item {
    fn done(&self) -> u64 {
        if self.pieces.is_empty() { self.got } else { self.pieces.iter().map(|p| p.done).sum() }
    }
    /// It has begun and is not over: a bar shows how far it is.
    fn live(&self) -> bool {
        matches!(self.status, St::Queued | St::Downloading | St::Paused | St::Error) && (self.done() > 0 || self.status == St::Downloading)
    }
    fn part(&self) -> Option<PathBuf> {
        self.file.as_ref().map(|f| f.with_added_extension("dhpart"))
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    settings: Settings,
    items: Vec<Item>,
    /// The Electron edition's list was brought.
    imported: bool,
}
struct Task {
    stop: Arc<AtomicBool>,
    last: (Instant, u64),
    _busy: dh_core::proc::Busy,
}
#[derive(Default)]
struct State {
    d: Saved,
    tasks: HashMap<u64, Task>,
    dirty: bool,
    inside: bool,
    /// Bytes per second of everything together, about once a second since the queue began to move.
    rates: Vec<f32>,
    measured: Option<Instant>,
    /// Downloads with something in the disk's cache that the list on disk is about to count on.
    wrote: HashSet<u64>,
    saved: Option<Instant>,
    save_error: Option<Say>,
    /// What ended and was not told yet: its name, and why it did not work.
    news: Vec<(String, Option<Say>)>,
    told: Option<Instant>,
}

/// Bytes per second. `take` says how long to wait. When the next one may go, and the rate that this counts on.
#[derive(Default)]
struct Throttle(Mutex<(Option<Instant>, u64)>);
impl Throttle {
    fn take(&self, n: usize, rate: u64) -> Duration {
        let now = Instant::now();
        let mut s = lock(&self.0);
        if s.1 != rate {
            *s = (None, rate); // the queue made at the old speed does not count any more
        }
        if rate == 0 {
            return Duration::ZERO;
        }
        let start = s.0.unwrap_or(now).max(now);
        s.0 = Some(start + Duration::from_secs_f64(n as f64 / rate as f64));
        start - now
    }
}

/// Many small downloads end one after the other: one message for all of them.
const TELLS: Duration = Duration::from_secs(15);
/// Title and text of the message about what ended.
fn told(news: &[(String, Option<Say>)]) -> (Say, Say) {
    if let [(name, why)] = news {
        return match why {
            None => (say!("Download pronto", "Download finished"), name.clone().into()),
            Some(e) => (say!("O download parou", "The download stopped"), Say::new(format!("{name}: {}", e.pt), format!("{name}: {}", e.en))),
        };
    }
    let bad = news.iter().filter(|n| n.1.is_some()).count();
    let title = match (news.len() - bad, bad) {
        (n, 0) => say!("{} downloads prontos", "{} downloads finished", n),
        (0, n) => say!("{} downloads pararam", "{} downloads stopped", n),
        (n, bad) => Say::new(format!("{n} {}, {bad} com erro", if n == 1 { "download pronto" } else { "downloads prontos" }), format!("{n} {} finished, {bad} failed", if n == 1 { "download" } else { "downloads" })),
    };
    (title, news.iter().map(|n| n.0.as_str()).collect::<Vec<_>>().join(", ").into())
}
/// Only for who is not looking at DarkHub.
fn tell(news: &[(String, Option<Say>)]) {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let mut pid = 0;
    // SAFETY: only asks whose window is in front; without one the number stays 0
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    if pid != std::process::id() {
        let (title, body) = told(news);
        let pt = crate::lang() == dh_core::i18n::Lang::Pt;
        let of = |s: Say| if pt { s.pt } else { s.en };
        crate::notify(&of(title), &of(body));
    }
}

struct Engine {
    s: Mutex<State>,
    bell: Condvar,
    file: PathBuf,
    all: Throttle,
    wake: Box<dyn Fn() + Send + Sync>,
    /// The list is there and another program keeps it: nothing is written over it.
    unread: bool,
}

enum Stop {
    /// The user, or the hours.
    Asked,
    /// No network, or the server is out of reach: worth waiting for.
    Offline(Say),
    /// The server asks to come back in a moment: a few more tries, not before the seconds that it said.
    Busy(Say, u64),
    Failed(Say),
    /// This PC, and not the network: the disk is full, or went away. Trying again changes nothing.
    Here(Say),
}
/// What Windows answered when the file could not be written.
fn disk(e: std::io::Error) -> Stop {
    // ERROR_HANDLE_DISK_FULL and ERROR_DISK_FULL
    Stop::Here(if matches!(e.raw_os_error(), Some(39 | 112)) {
        say!("O disco encheu. Libere espaço e tente de novo.", "The disk is full. Free some space and try again.")
    } else {
        say!("Não foi possível gravar o arquivo: {}", "The file could not be written: {}", words(&e))
    })
}
impl<T: Into<Say>> From<T> for Stop {
    fn from(e: T) -> Self {
        Stop::Failed(e.into())
    }
}

/// A connection that is open and brings nothing.
const IDLE: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 60 });
fn agent(url: &str, body: Option<Duration>) -> ureq::Agent {
    use ureq::config::AutoHeaderValue;
    let secure = url.starts_with("https:");
    let tls = ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    let c = ureq::Agent::config_builder()
        .https_only(secure) // an https link never ends in plain http
        .max_redirects(8)
        .http_status_as_error(false)
        .timeout_resolve(Some(Duration::from_secs(20)))
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(body)
        .timeout_per_read(Some(IDLE))
        .proxy(if near(url) { None } else { web::proxy() })
        .accept_encoding(AutoHeaderValue::Provided(Arc::new("identity".into())))
        .user_agent("DarkHub")
        .tls_config(tls);
    c.build().into()
}

/// A name without a dot, such as `http://nas/`, is of the local network: a proxy does not know it.
fn near(url: &str) -> bool {
    url.parse::<ureq::http::Uri>().is_ok_and(|u| u.host().is_some_and(|h| !h.contains(['.', ':'])))
}

pub(crate) fn net(e: ureq::Error) -> Say {
    match e {
        ureq::Error::RequireHttpsOnly(_) => say!("O servidor tentou redirecionar de HTTPS para HTTP inseguro. Download bloqueado.", "The server tried to redirect from HTTPS to insecure HTTP. Download blocked."),
        ureq::Error::TooManyRedirects => say!("Redirecionamentos demais.", "Too many redirects."),
        ureq::Error::Timeout(_) => say!("O servidor demorou demais para responder.", "The server took too long to answer."),
        ureq::Error::HostNotFound => say!("Endereço não encontrado.", "Address not found."),
        // Windows' own name errors: no such name, or no DNS server answering
        ureq::Error::Io(e) if matches!(e.raw_os_error(), Some(11001..=11004)) => say!("Endereço não encontrado. Confira o link e a sua internet.", "Address not found. Check the link and your internet."),
        ureq::Error::Io(e) if e.raw_os_error() == Some(10061) => say!("O servidor recusou a conexão.", "The server refused the connection."),
        ureq::Error::Io(e) => broke(&e),
        ureq::Error::StatusCode(c) => http(c),
        ureq::Error::ConnectProxyFailed(e) => say!("O proxy do Windows não deixou a conexão passar ({}). Confira em Configurações, Rede e internet, Proxy.", "The proxy of Windows did not let the connection through ({}). Check it in Settings, Network and internet, Proxy.", e.trim()),
        ureq::Error::NativeTls(e) => secure(&e.to_string()),
        e => e.to_string().into(),
    }
}
/// Why the encrypted connection did not open; Windows only gives a number inside of a text.
fn secure(text: &str) -> Say {
    let code = text.split("(os error ").nth(1).and_then(|n| n.split(')').next()?.parse::<i32>().ok()).unwrap_or(0) as u32;
    // SEC_E_WRONG_PRINCIPAL, UNTRUSTED_ROOT, CERT_UNKNOWN and CERT_EXPIRED; CRYPT_E_REVOKED; every CERT_E and TRUST_E
    if matches!(code, 0x8009_0322 | 0x8009_0325 | 0x8009_0327 | 0x8009_0328 | 0x8009_2010 | 0x800B_0000..=0x800B_FFFF) {
        return say!("O certificado do servidor não é válido. Confira a data do PC. Em hotel ou loja, faça antes o login da rede no navegador.", "The certificate of the server is not valid. Check the date of the PC. In a hotel or shop, sign in to the network in the browser first.");
    }
    say!("A conexão segura não abriu: {}", "The secure connection did not open: {}", text.split(" (os error").next().unwrap_or_default())
}
/// In the words of Windows, without the number that Rust adds to them.
pub(crate) fn words(e: &std::io::Error) -> String {
    e.to_string().split(" (os error").next().unwrap_or_default().into()
}
fn broke(e: &std::io::Error) -> Say {
    if e.kind() == std::io::ErrorKind::UnexpectedEof {
        return say!("O servidor fechou a conexão no meio.", "The server closed the connection in the middle.");
    }
    say!("A conexão falhou: {}", "The connection failed: {}", words(e))
}
/// What says that it is still the same file: its tag, or else its date. A date of a moment ago says when the server
/// answered, and not when the file was made: it is another one in each answer.
fn tag(h: &ureq::http::HeaderMap) -> String {
    let get = |n: &str| h.get(n).map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned());
    let time = |s: &str| chrono::DateTime::parse_from_rfc2822(s.trim()).ok();
    get("etag").or_else(|| {
        let made = get("last-modified")?;
        let now = get("date").and_then(|d| time(&d)).map_or_else(chrono::Utc::now, |d| d.to_utc());
        (now - time(&made)?.to_utc() > chrono::TimeDelta::seconds(60)).then_some(made)
    }).unwrap_or_default()
}
fn lost(e: ureq::Error) -> Stop {
    use ureq::Error::{ConnectionFailed, HostNotFound, Io, Timeout};
    let off = matches!(e, Timeout(_) | HostNotFound | Io(_) | ConnectionFailed);
    if off { Stop::Offline(net(e)) } else { Stop::Failed(net(e)) }
}
fn http(code: u16) -> Say {
    match code {
        401 | 403 => say!("O servidor recusou o acesso (HTTP {}).", "The server refused access (HTTP {}).", code),
        429 => say!("O servidor pediu para esperar: foram pedidos demais em pouco tempo (HTTP 429).", "The server asked to wait: there were too many requests in a short time (HTTP 429)."),
        511 => say!("Esta rede pede um login antes de liberar a internet. Abra o navegador e entre nela.", "This network asks for a sign-in before it lets you on the internet. Open the browser and sign in to it."),
        404 | 410 => say!("O arquivo não existe mais nesse endereço (HTTP {}).", "The file is no longer at that address (HTTP {}).", code),
        _ => say!("O servidor respondeu HTTP {}.", "The server answered HTTP {}.", code),
    }
}

/// Seconds that the server asks to wait, up to ten minutes. A date instead of a number is rare: the usual pause does.
fn later(h: &ureq::http::HeaderMap) -> u64 {
    h.get("retry-after").and_then(|v| v.to_str().ok()?.trim().parse::<u64>().ok()).unwrap_or(0).min(600)
}

struct Probe {
    size: u64,
    resumable: bool,
    etag: String,
    name: Option<String>,
    url: String,
    html: bool,
    /// The kind that the server says it is.
    kind: String,
}

fn get(url: &str, referer: &str, range: Option<(u64, u64)>, etag: &str) -> Result<ureq::http::Response<ureq::Body>, Stop> {
    // A piece that stalls is asked again from where it was; the limit is not a failure while bytes arrive.
    let mut r = agent(url, range.map(|_| Duration::from_secs(120))).get(url);
    if !referer.is_empty() {
        r = r.header("Referer", referer);
    }
    if let Some((a, b)) = range {
        r = r.header("Range", format!("bytes={a}-{}", b - 1));
        // a file replaced in the middle must not be mixed with the old one
        if !etag.is_empty() && !etag.starts_with("W/") {
            r = r.header("If-Range", etag);
        }
    }
    r.call().map_err(lost)
}

fn probe(url: &str, referer: &str) -> Result<Probe, Stop> {
    use ureq::ResponseExt;
    let r = get(url, referer, Some((0, 1)), "")?;
    let h = |n: &str| r.headers().get(n).map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned());
    let (size, resumable) = match r.status().as_u16() {
        206 => {
            let n = h("content-range").and_then(|c| c.rsplit('/').next()?.trim().parse().ok()).unwrap_or(0);
            (n, n > 0)
        }
        // packed on the way: the size is not that of the file
        200 if h("content-encoding").is_some_and(|e| e != "identity") => (0, false),
        200 => (h("content-length").and_then(|c| c.trim().parse().ok()).unwrap_or(0), false),
        // an empty file has no first byte
        416 if h("content-range").is_some_and(|c| c.trim().ends_with("/0")) => (0, false),
        c @ (429 | 500 | 502..=504) => return Err(Stop::Busy(http(c), later(r.headers()))),
        c => return Err(http(c).into()),
    };
    let kind = h("content-type").and_then(|c| Some(c.split(';').next()?.trim().to_lowercase())).unwrap_or_default();
    Ok(Probe { size, resumable, etag: tag(r.headers()), html: kind == "text/html", kind, name: h("content-disposition").and_then(|d| disposition(&d)), url: r.get_uri().to_string() })
}

impl Engine {
    fn open(file: PathBuf, electron: &Path, wake: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        let mut unread = false;
        let mut d = match settings::read(&file) {
            Ok(Some(b)) => serde_json::from_slice::<Saved>(&b).unwrap_or_else(|_| {
                unread = std::fs::rename(&file, file.with_extension("damaged.json")).is_err(); // kept, for the owner to look at
                Saved { imported: true, ..Default::default() }
            }),
            Ok(None) => Saved::default(),
            Err(_) => {
                unread = true;
                Saved { imported: true, ..Default::default() }
            }
        };
        let save_error = unread.then(|| say!("Outro programa está usando a lista de downloads, e ela não pôde ser lida. Para não apagar nada, o que mudar agora não fica salvo. Abra o DarkHub de novo.", "Another program is using the list of downloads, and it could not be read. So that nothing is erased, what changes now is not saved. Open DarkHub again."));
        if !d.imported {
            import(&mut d, electron);
            d.imported = true;
        }
        for i in &mut d.items {
            // what the closing of the app or the hours stopped goes back to the queue; what the user paused stays
            if i.status == St::Downloading || i.status == St::Paused && i.by_schedule {
                (i.status, i.by_schedule) = (St::Queued, false);
            }
        }
        let e = Arc::new(Self { s: Mutex::new(State { d, inside: true, save_error, ..Default::default() }), bell: Condvar::new(), file, unread, all: Throttle::default(), wake: Box::new(wake) });
        let me = Arc::downgrade(&e);
        std::thread::spawn(move || while me.upgrade().is_some_and(|e| e.turn()) {});
        e
    }

    /// One look at the queue. Sleeps when there is nothing to do.
    fn turn(self: Arc<Self>) -> bool {
        let mut s = lock(&self.s);
        let sch = s.d.settings.schedule.clone();
        let inside = !sch.enabled || inside(chrono::Timelike::num_seconds_from_midnight(&chrono::Local::now().time()) / 60, &sch.start, &sch.stop);
        if inside != s.inside {
            s.inside = inside;
            let State { d, tasks, .. } = &mut *s;
            for i in &mut d.items {
                if !inside && let Some(t) = tasks.remove(&i.id) {
                    t.stop.store(true, Relaxed);
                    i.status = St::Queued; // it waits for the hours, and may be paused like any other
                }
            }
            s.dirty = true;
        }
        while s.inside && s.tasks.len() < s.d.settings.max_concurrent {
            let Some(i) = s.d.items.iter_mut().find(|i| i.status == St::Queued) else { break };
            (i.status, i.error, i.speed) = (St::Downloading, None, 0.0);
            let (id, stop) = (i.id, Arc::new(AtomicBool::new(false)));
            let last = (Instant::now(), i.done());
            let _busy = dh_core::proc::Busy::long("downloads em andamento (voltam para a fila ao abrir o app)", "running downloads (back in the queue when the app opens)");
            s.tasks.insert(id, Task { stop: stop.clone(), last, _busy });
            s.wrote.insert(id);
            let me = self.clone();
            std::thread::spawn(move || {
                let r = me.run(id, &stop);
                let mut s = lock(&me.s);
                if stop.load(Relaxed) && !matches!(r, Err(Stop::Failed(_))) || !s.tasks.get(&id).is_some_and(|t| Arc::ptr_eq(&t.stop, &stop)) {
                    return; // whoever stopped it already wrote the state
                }
                s.tasks.remove(&id);
                let State { d, news, .. } = &mut *s;
                if let Some(i) = d.items.iter_mut().find(|i| i.id == id) {
                    match r {
                        Ok(()) => {
                            i.status = St::Completed;
                            news.push((i.name.clone(), i.page.then(|| say!("veio uma página da web, e não o arquivo.", "a web page came, and not the file."))));
                        }
                        Err(Stop::Failed(e) | Stop::Offline(e) | Stop::Busy(e, _) | Stop::Here(e)) => {
                            news.push((i.name.clone(), Some(e.clone())));
                            (i.status, i.error) = (St::Error, Some(e));
                        }
                        Err(Stop::Asked) => {}
                    }
                }
                s.dirty = true;
                drop(s);
                me.bell.notify_all();
                (me.wake)();
            });
        }
        let State { d, tasks, .. } = &mut *s;
        for i in &mut d.items {
            if let Some(t) = tasks.get_mut(&i.id) {
                let (now, done) = (Instant::now(), i.done());
                let dt = (now - t.last.0).as_secs_f64();
                if dt > 0.4 {
                    let v = done.saturating_sub(t.last.1) as f64 / dt;
                    i.speed = if i.speed > 0.0 { i.speed * 0.6 + v * 0.4 } else { v };
                    t.last = (now, done);
                }
            }
        }
        if !s.news.is_empty() && s.told.is_none_or(|t| t.elapsed() > TELLS) {
            s.told = Some(Instant::now());
            let news = std::mem::take(&mut s.news);
            if !cfg!(test) {
                std::thread::spawn(move || tell(&news));
            }
        }
        let busy = !s.tasks.is_empty();
        if !busy {
            s.rates.clear();
        } else if s.measured.is_none_or(|m| m.elapsed() > Duration::from_millis(900)) {
            s.measured = Some(Instant::now());
            let all: f64 = s.d.items.iter().filter(|i| i.status == St::Downloading).map(|i| i.speed).sum();
            if s.rates.len() == 120 {
                s.rates.remove(0);
            }
            s.rates.push(all as f32);
        }
        if !self.unread && (s.dirty || busy && s.saved.is_none_or(|t| t.elapsed() > SAVES)) {
            s.dirty = false;
            let json = serde_json::to_vec(&s.d).expect("plain data");
            let State { d, tasks, wrote, .. } = &mut *s;
            let parts: Vec<PathBuf> = d.items.iter().filter(|i| wrote.contains(&i.id) && i.status != St::Completed && i.done() > 0).filter_map(Item::part).collect();
            wrote.retain(|i| tasks.contains_key(i));
            // the screen and the downloads do not wait for the disk
            drop(s);
            // the bytes first: a list that says they are there, after a power cut, would leave a hole in the file
            for p in parts {
                _ = std::fs::OpenOptions::new().write(true).open(p).and_then(|f| f.sync_data()); // gone: cancelled or finished meanwhile
            }
            let r = settings::write_atomic(&self.file, &json);
            s = lock(&self.s);
            s.saved = Some(Instant::now());
            s.save_error = r.err().map(|e| say!("A lista não pôde ser salva: {}", "The list could not be saved: {}", e));
            if s.dirty {
                return true; // changed meanwhile, and its bell has already rung
            }
        }
        if busy {
            (self.wake)();
        }
        let idle = if busy || !s.news.is_empty() { 1 } else if sch.enabled { 20 } else { 3600 };
        let weak = Arc::downgrade(&self);
        let (g, _) = self.bell.wait_timeout(s, Duration::from_secs(idle)).unwrap_or_else(|e| e.into_inner());
        drop(g);
        drop(self);
        weak.strong_count() > 0
    }

    fn edit<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        let mut s = lock(&self.s);
        s.dirty = true;
        let r = f(&mut s);
        drop(s);
        self.bell.notify_all();
        r
    }

    fn add(&self, new: Item) -> Result<(), Say> {
        let url = check_url(&new.url)?;
        let sha = new.sha256.trim().to_lowercase();
        if !sha.is_empty() && (sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit())) {
            return Err(say!("O SHA-256 tem 64 letras e números (0 a 9, a a f).", "A SHA-256 has 64 letters and digits (0 to 9, a to f)."));
        }
        let referer = new.referer.trim().to_string();
        if !referer.is_empty() && check_url(&referer).is_err() {
            return Err(say!("O Referer precisa começar com http:// ou https://.", "The Referer must start with http:// or https://."));
        }
        let locked = !new.name.trim().is_empty();
        let name = if locked { clean_name(&new.name) } else { name_in(&url) };
        self.edit(|s| {
            let id = s.d.items.iter().map(|i| i.id).max().unwrap_or(0) + 1;
            let connections = if new.connections > 0 { new.connections.min(s.d.settings.max_connections) } else { s.d.settings.default_connections };
            s.d.items.push(Item { id, url: url.into(), name, locked, sha256: sha, referer, connections, limit_kb: new.limit_kb, ..Default::default() });
        });
        Ok(())
    }

    fn pause(&self, id: Option<u64>) {
        self.edit(|s| {
            for i in s.d.items.iter_mut().filter(|i| id.is_none_or(|x| x == i.id) && matches!(i.status, St::Queued | St::Downloading)) {
                i.status = St::Paused;
                if let Some(t) = s.tasks.remove(&i.id) {
                    t.stop.store(true, Relaxed);
                }
            }
        });
    }
    fn resume(&self, id: Option<u64>) {
        // "all" does not bring back what was cancelled on purpose
        self.edit(|s| s.d.items.iter_mut().filter(|i| if let Some(x) = id { x == i.id && i.status != St::Completed && i.status != St::Downloading } else { matches!(i.status, St::Paused | St::Error) }).for_each(|i| i.status = St::Queued));
    }
    /// Goes on with another address of the same file. `run` compares the size and the tag, and starts again if it is another one.
    fn relink(&self, id: u64, url: &str) -> Result<(), Say> {
        let url = check_url(url)?;
        self.edit(|s| if let Some(i) = s.d.items.iter_mut().find(|i| i.id == id && matches!(i.status, St::Paused | St::Error)) {
            if i.file.is_none() && !i.locked {
                i.name = name_in(&url);
            }
            i.url = url.into();
            i.status = St::Queued;
        });
        Ok(())
    }
    /// Stops it and deletes what was half downloaded. A finished file is never touched.
    fn cancel(&self, id: u64, forget: bool) {
        self.edit(|s| {
            if let Some(t) = s.tasks.remove(&id) {
                t.stop.store(true, Relaxed);
            }
            let Some(at) = s.d.items.iter().position(|i| i.id == id) else { return };
            let i = &mut s.d.items[at];
            if i.status != St::Completed {
                // the window waits for this lock, and a large file takes a moment to go; an antivirus may hold it
                if let Some(p) = i.part() {
                    std::thread::spawn(move || {
                        for _ in 0..10 {
                            match std::fs::remove_file(&p) {
                                Err(e) if e.kind() != std::io::ErrorKind::NotFound => std::thread::sleep(Duration::from_millis(300)),
                                _ => break, // it may not exist yet
                            }
                        }
                    });
                }
                (i.status, i.file, i.got) = (St::Canceled, None, 0);
                i.pieces.clear();
            }
            if forget {
                s.d.items.remove(at);
            }
        });
    }

    /// Changes the item of a running task, or stops when it is no longer the one running.
    fn with<R>(&self, id: u64, stop: &AtomicBool, f: impl FnOnce(&mut Item) -> R) -> Result<R, Stop> {
        let mut s = lock(&self.s);
        if stop.load(Relaxed) {
            return Err(Stop::Asked);
        }
        s.d.items.iter_mut().find(|i| i.id == id).map(f).ok_or(Stop::Asked)
    }

    fn run(&self, id: u64, stop: &AtomicBool) -> Result<(), Stop> {
        let set = lock(&self.s).d.settings.clone();
        let it = self.with(id, stop, |i| i.clone())?;
        let tries = set.retries + 1;
        let halt = AtomicBool::new(false);
        // Tries again with a growing pause; any progress gives the tries back. What already began waits for hours for
        // the network, and not only the few tries of a server that refuses.
        let again = |n: &mut (u32, u32), began: bool, before: u64, now: u64, e: Stop| -> Result<(), Stop> {
            if now > before {
                *n = (0, 0);
            }
            let (count, max, e, least) = match e {
                Stop::Asked | Stop::Here(_) => return Err(e),
                Stop::Failed(e) => (&mut n.0, tries, e, 0),
                Stop::Busy(e, least) => (&mut n.0, tries, e, least),
                Stop::Offline(e) => (&mut n.1, if began && tries > 1 { 1000 } else { tries }, e, 0),
            };
            *count += 1;
            if *count >= max {
                return Err(e.into());
            }
            if now <= before {
                self.with(id, stop, |i| i.error = Some(e))?;
            }
            let end = Instant::now() + Duration::from_secs((1 << (*count - 1).min(4)).min(15).max(least));
            while Instant::now() < end && !stop.load(Relaxed) && !halt.load(Relaxed) {
                std::thread::sleep(Duration::from_millis(100));
            }
            Ok(())
        };
        let mut attempt = (0, 0);
        let p = loop {
            match probe(&it.url, &it.referer) {
                Ok(p) => break p,
                Err(e @ (Stop::Offline(_) | Stop::Busy(..))) => again(&mut attempt, it.size > 0 || it.done() > 0, 0, 0, e)?,
                Err(e) => return Err(e),
            }
            self.with(id, stop, |_| ())?;
        };
        let part_there = it.part().is_some_and(|p| p.is_file());
        if let Some(root) = it.file.as_ref().and_then(|f| f.ancestors().last()).filter(|r| !part_there && it.resumable && it.done() > 0 && !r.exists()) {
            return Err(say!("O disco {} não está ligado, e o que já veio está nele. Conecte o disco e tente de novo.", "The disk {} is not connected, and what already came is on it. Connect it and try again.", root.display()).into());
        }
        // a link that expired ends in a login page or in a message of the site, and a server in trouble may refuse parts
        // for a while: none is a reason to delete what already came
        if part_there && it.resumable && it.done() > 0 {
            if p.html && !it.page && !web_page(&it.name) {
                return Err(say!("O link agora abre uma página da web, e não o arquivo. O que já veio continua guardado: troque o link para continuar.", "The link now opens a web page, and not the file. What already came is kept: change the link to go on.").into());
            }
            if !p.resumable {
                return Err(say!("O servidor não aceita mais continuar de onde parou. O que já veio continua guardado: tente mais tarde, ou tire da lista e baixe do zero.", "The server no longer accepts going on from where it stopped. What already came is kept: try later, or remove it from the list and download it again.").into());
            }
        }
        // a file that changed there, or lost its half here, starts again
        let fresh = !p.resumable || !part_there || it.pieces.is_empty() || it.size != p.size || (!it.etag.is_empty() && it.etag != p.etag);
        let file = match it.file.clone().filter(|_| !fresh) {
            Some(f) => f,
            None => {
                if let Some(old) = it.part().filter(|_| part_there) {
                    std::fs::remove_file(old).map_err(disk)?;
                }
                let name = if it.locked { it.name.clone() } else { p.name.as_deref().map_or_else(|| name_at_the_end(&it.name, &p), clean_name) };
                let dir = if set.organize_by_category { set.download_dir.join(category(&name)) } else { set.download_dir.clone() };
                std::fs::create_dir_all(&dir).map_err(|e| say!("Não foi possível criar {}: {}", "Could not create {}: {}", dir.display(), words(&e)))?;
                self.reserve(id, stop, &dir, &name)?
            }
        };
        let part = file.with_added_extension("dhpart");
        // one that goes on already took its place on the disk
        if let Some(free) = free_space(file.parent().expect("has a folder"))
            && free < p.size.saturating_sub(part.metadata().map_or(0, |m| m.len()))
        {
            return Err(say!("Espaço em disco insuficiente.", "Not enough disk space.").into());
        }
        let f = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(&part).map_err(disk)?;
        let pieces = self.with(id, stop, |i| {
            if fresh {
                let n = if it.connections > 0 { it.connections } else { auto(p.size) }.min(set.max_connections);
                (i.pieces, i.got) = (if p.resumable { plan(p.size, n) } else { vec![] }, 0);
            }
            (i.size, i.resumable, i.etag) = (p.size, p.resumable, p.etag.clone());
            i.page = p.html && !web_page(&i.name);
            i.error = None;
            i.pieces.clone()
        })?;
        let (one, limit) = (Throttle::default(), it.limit_kb * 1024);
        let everybody = || lock(&self.s).d.settings.limit_kb * 1024;
        let wait = |n: usize| {
            let all = everybody();
            let mut left = one.take(n, limit).max(self.all.take(n, all));
            // the wait for a low limit may be long, and the person has just raised it
            while !left.is_zero() && !stop.load(Relaxed) && !halt.load(Relaxed) && everybody() == all {
                let nap = left.min(Duration::from_millis(200));
                std::thread::sleep(nap);
                left -= nap;
            }
        };
        if p.resumable {
            f.set_len(p.size).map_err(disk)?;
            let next = AtomicU64::new(0);
            let todo: Vec<usize> = (0..pieces.len()).filter(|i| pieces[*i].done < pieces[*i].end - pieces[*i].start).collect();
            let n = (if it.connections > 0 { it.connections } else { auto(p.size) }).min(set.max_connections).min(todo.len());
            std::thread::scope(|sc| {
                let all: Vec<_> = (0..n)
                    .map(|_| {
                        sc.spawn(|| -> Result<(), Stop> {
                            while let Some(&k) = todo.get(next.fetch_add(1, Relaxed) as usize) {
                                // counted from the failure before: a refusal comes too fast for anything to arrive meanwhile
                                let (mut attempt, mut before) = ((0, 0), self.with(id, stop, |i| i.done())?);
                                loop {
                                    if halt.load(Relaxed) {
                                        return Ok(());
                                    }
                                    let Piece { start, end, done } = self.with(id, stop, |i| i.pieces[k].clone())?;
                                    let mut at = start + done;
                                    // the address where the link ends may last less than the download: after a refusal, the link itself
                                    let from = if attempt.0 > 0 { &it.url } else { &p.url };
                                    let r = self.piece(from, &p, &it.referer, (at, end), &mut |b| {
                                        if halt.load(Relaxed) {
                                            return Err(Stop::Asked);
                                        }
                                        write_at(&f, b, at).map_err(disk)?;
                                        at += b.len() as u64;
                                        self.with(id, stop, |i| (i.pieces[k].done, i.error) = (at - start, None))?;
                                        wait(b.len());
                                        Ok(())
                                    });
                                    match r {
                                        Ok(()) => break,
                                        // a server that takes only a few connections refuses this one while the others go on: only
                                        // when nothing at all comes is it a failure
                                        Err(e) => {
                                            let now = self.with(id, stop, |i| i.done())?;
                                            again(&mut attempt, true, before, now, e).inspect_err(|_| halt.store(true, Relaxed))?;
                                            before = now;
                                        }
                                    }
                                }
                            }
                            Ok(())
                        })
                    })
                    .collect();
                // the failure that made the others stop is the one to tell
                let mut out = Ok(());
                for r in all {
                    match r.join().unwrap_or_else(|_| Err(say!("Uma parte parou sem resposta.", "A part stopped without an answer.").into())) {
                        Err(e @ (Stop::Failed(_) | Stop::Here(_))) => out = Err(e),
                        Err(e) if out.is_ok() => out = Err(e),
                        _ => {}
                    }
                }
                out
            })?;
        } else {
            let mut attempt = (0, 0);
            loop {
                f.set_len(0).map_err(disk)?; // the server always starts from the beginning
                self.with(id, stop, |i| i.got = 0)?;
                let mut at = 0u64;
                let r = (|| -> Result<(), Stop> {
                    let mut r = get(&p.url, &it.referer, None, "")?;
                    if r.status() != 200 {
                        return Err(http(r.status().as_u16()).into());
                    }
                    self.read(r.body_mut().as_reader(), &mut |b| {
                        write_at(&f, b, at).map_err(disk)?;
                        at += b.len() as u64;
                        self.with(id, stop, |i| (i.got, i.error) = (at, None))?;
                        wait(b.len());
                        Ok(())
                    })?;
                    if p.size > 0 && at != p.size {
                        return Err(early().into());
                    }
                    Ok(())
                })();
                let e = match r {
                    Ok(()) => break,
                    // progress is lost each time, so it does not give tries back, nor is it worth hours of new starts
                    Err(Stop::Offline(e)) if at > 0 => Stop::Failed(e),
                    Err(e) => e,
                };
                again(&mut attempt, true, 0, 0, e).inspect_err(|e| if !matches!(e, Stop::Asked) {
                    // it starts over anyway: what came is of no use, and may be what filled the disk
                    _ = f.set_len(0);
                    _ = self.with(id, stop, |i| i.got = 0);
                })?;
            }
        }
        f.sync_all().map_err(disk)?;
        let size = f.metadata()?.len();
        drop(f);
        if !it.sha256.is_empty() && web::sha256_file(&part)? != it.sha256 {
            std::fs::remove_file(&part)?;
            self.with(id, stop, |i| {
                i.pieces.clear();
                i.got = 0;
            })?;
            return Err(say!("O SHA-256 do arquivo não confere. O arquivo foi descartado.", "The SHA-256 of the file does not match. The file was discarded.").into());
        }
        // from the internet: Windows checks it before opening, as with a browser
        let _ = std::fs::write(PathBuf::from(format!("{}:Zone.Identifier", part.display())), "[ZoneTransfer]\r\nZoneId=3\r\n"); // drives without NTFS have nowhere to keep it
        // paused during the check of the file: it goes on from here, with nothing to download again
        self.with(id, stop, |_| ())?;
        let mut end = file.clone();
        if end.exists() {
            end = self.reserve(id, stop, file.parent().expect("has a folder"), &file.file_name().expect("has a name").to_string_lossy())?;
        }
        std::fs::rename(&part, &end).map_err(|e| {
            // what came is still under the first name, and the next try looks for it there
            _ = self.with(id, stop, |i| i.file = Some(file.clone()));
            disk(e)
        })?;
        // from now on the file is there, whatever was pressed in this instant
        let mut s = lock(&self.s);
        if s.tasks.get(&id).is_none_or(|t| std::ptr::eq(&*t.stop, stop))
            && let Some(i) = s.d.items.iter_mut().find(|i| i.id == id)
        {
            i.name = end.file_name().expect("has a name").to_string_lossy().into();
            (i.file, i.size, i.got, i.status) = (Some(end), size, size, St::Completed);
            i.pieces.clear();
            s.dirty = true;
        }
        drop(s);
        self.bell.notify_all();
        Ok(())
    }

    /// Picks a name that nobody uses, on disk or in the list, and keeps it for this item.
    fn reserve(&self, id: u64, stop: &AtomicBool, dir: &Path, name: &str) -> Result<PathBuf, Stop> {
        loop {
            let taken: Vec<PathBuf> = lock(&self.s).d.items.iter().filter(|i| i.id != id).filter_map(|i| i.file.clone()).collect();
            // without the lock: the window waits for it, and the folder may be on a slow disk
            let f = unique(dir, name, |p| p.exists() || p.with_added_extension("dhpart").exists() || taken.iter().any(|t| t == p));
            let mut s = lock(&self.s);
            if stop.load(Relaxed) {
                return Err(Stop::Asked);
            }
            if s.d.items.iter().any(|i| i.id != id && i.file.as_ref() == Some(&f)) {
                continue; // another one took it meanwhile
            }
            let i = s.d.items.iter_mut().find(|i| i.id == id).ok_or(Stop::Asked)?;
            i.name = f.file_name().expect("has a name").to_string_lossy().into();
            i.file = Some(f.clone());
            return Ok(f);
        }
    }

    fn piece(&self, url: &str, p: &Probe, referer: &str, (from, to): (u64, u64), sink: &mut dyn FnMut(&[u8]) -> Result<(), Stop>) -> Result<(), Stop> {
        let mut r = get(url, referer, Some((from, to)), &p.etag)?;
        let h = |n: &str| r.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or_default().trim();
        let range = h("content-range");
        // the size and the tag say that it is another file, also to who does not look at `If-Range`
        let other = range.rsplit('/').next().and_then(|n| n.trim().parse::<u64>().ok()).is_some_and(|n| n != p.size)
            || !h("etag").is_empty() && p.etag.ends_with('"') && h("etag") != p.etag;
        // some servers answer another range than the one asked
        if r.status() != 206 || other || !range.starts_with(&format!("bytes {from}-")) {
            let c = r.status().as_u16();
            if matches!(c, 429 | 503) {
                return Err(Stop::Busy(http(c), later(r.headers())));
            }
            return Err(if c >= 400 { http(c) } else { say!("O servidor parou de aceitar downloads parciais, ou o arquivo mudou. Tente de novo.", "The server stopped accepting partial downloads, or the file changed. Try again.") }.into());
        }
        let mut left = to - from;
        self.read(r.body_mut().as_reader().take(left), &mut |b| {
            left -= b.len() as u64;
            sink(b)
        })?;
        if left > 0 { Err(early().into()) } else { Ok(()) }
    }
    fn read(&self, mut r: impl Read, sink: &mut dyn FnMut(&[u8]) -> Result<(), Stop>) -> Result<(), Stop> {
        let mut b = vec![0; 128 << 10];
        loop {
            match r.read(&mut b) {
                Ok(0) => return Ok(()),
                Ok(n) => sink(&b[..n])?,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(Stop::Offline(broke(&e))),
            }
        }
    }
}

/// All of it: Windows may take only a part.
fn write_at(f: &std::fs::File, mut b: &[u8], mut at: u64) -> std::io::Result<()> {
    while !b.is_empty() {
        match f.seek_write(b, at)? {
            0 => return Err(std::io::ErrorKind::WriteZero.into()),
            n => (b, at) = (&b[n..], at + n as u64),
        }
    }
    Ok(())
}

/// A file that is a page on purpose.
fn web_page(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|x| ["html", "htm", "xhtml", "mht", "mhtml"].contains(&x.1.to_lowercase().as_str()))
}

fn early() -> Say {
    say!("A conexão fechou antes do fim.", "The connection closed before the end.")
}

/// Settings and history of the Electron edition, read only. Unfinished ones come paused and start again:
/// both editions writing to the same half file would damage it.
fn import(d: &mut Saved, dir: &Path) {
    let read = |n: &str| std::fs::read(dir.join("downloads").join(n)).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    if let Some(s) = read("settings.json").and_then(|v| serde_json::from_value::<Settings>(v).ok()) {
        d.settings = s;
        d.settings.max_concurrent = d.settings.max_concurrent.clamp(1, 10);
        d.settings.max_connections = d.settings.max_connections.clamp(1, 64);
        d.settings.retries = d.settings.retries.min(20);
    }
    for v in read("queue.json").iter().flat_map(|v| v.as_array().into_iter().flatten()) {
        let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        let Ok(url) = check_url(&s("url")) else { continue };
        let done = s("status") == "completed";
        let size = v["size"].as_u64().unwrap_or(0);
        d.items.push(Item {
            id: d.items.len() as u64 + 1,
            url: url.into(),
            name: clean_name(&s("fileName")),
            locked: true,
            file: done.then(|| s("filePath").into()),
            size,
            got: if done { size } else { 0 },
            sha256: s("sha256"),
            referer: s("referer"),
            connections: v["connections"].as_u64().unwrap_or(0).min(64) as usize,
            limit_kb: v["speedLimitKBps"].as_u64().unwrap_or(0),
            status: if done { St::Completed } else if s("status") == "canceled" { St::Canceled } else { St::Paused },
            ..Default::default()
        });
    }
}

fn check_url(s: &str) -> Result<url::Url, Say> {
    let u = url::Url::parse(s.trim()).map_err(|_| say!("Link inválido.", "Invalid link."))?;
    if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none() {
        return Err(say!("Somente links http:// e https:// são aceitos.", "Only http:// and https:// links are accepted."));
    }
    Ok(u)
}

/// A name from a server or a link, made safe as one file name on Windows.
fn clean_name(s: &str) -> String {
    let s = percent_encoding::percent_decode_str(s).decode_utf8().map(|c| c.into_owned()).unwrap_or(s.into());
    // the direction marks make "exe.pdf" out of "fdp.exe"
    let s: String = s.chars().filter(|c| !c.is_control() && !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).collect();
    let s = s.rsplit(['/', '\\']).next().unwrap_or_default().replace(['<', '>', ':', '"', '|', '?', '*'], "_");
    let mut s = s.trim_end_matches(['.', ' ']).trim_start_matches(['.', ' ']).to_string();
    let stem = s.split('.').next().unwrap_or_default().trim_end().to_lowercase();
    let port = stem.strip_prefix("com").or(stem.strip_prefix("lpt")).is_some_and(|n| n.chars().count() == 1 && n.chars().all(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³')));
    let device = port || matches!(stem.as_str(), "con" | "prn" | "aux" | "nul" | "conin$" | "conout$");
    if s.is_empty() {
        return "download".into();
    }
    if device {
        s.insert(0, '_');
    }
    let n = s.chars().count();
    if n > 180 {
        let ext: String = s.rfind('.').map(|i| s[i..].chars().take(20).collect()).unwrap_or_default();
        s = s.chars().take(180 - ext.chars().count()).collect::<String>() + &ext;
        s.truncate(s.trim_end_matches(['.', ' ']).len());
    }
    s
}
/// `x.zip`, and not the version of `app-1.2`.
fn has_extension(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(n, x)| !n.is_empty() && (1..=8).contains(&x.len()) && x.bytes().all(|b| b.is_ascii_alphanumeric()) && x.bytes().any(|b| b.is_ascii_alphabetic()))
}
/// The server gave no name and the link has none that Windows would open: the address where it ended, or the kind of the file.
fn name_at_the_end(link: &str, p: &Probe) -> String {
    if has_extension(link) || p.html {
        return link.into();
    }
    let end = url::Url::parse(&p.url).map(|u| name_in(&u)).unwrap_or_default();
    if has_extension(&end) {
        return end;
    }
    let x = match p.kind.as_str() {
        "application/zip" | "application/x-zip-compressed" => Some(".zip".to_string()),
        "application/pdf" => Some(".pdf".into()),
        "application/x-7z-compressed" => Some(".7z".into()),
        "application/vnd.rar" | "application/x-rar-compressed" => Some(".rar".into()),
        "application/x-msdownload" | "application/vnd.microsoft.portable-executable" => Some(".exe".into()),
        "" | "application/octet-stream" | "text/plain" => None,
        // the others, as Windows knows them
        k if k.bytes().all(|b| b.is_ascii_alphanumeric() || b"/.+-_".contains(&b)) => winreg::RegKey::predef(winreg::enums::HKEY_CLASSES_ROOT).open_subkey(format!(r"MIME\Database\Content Type\{k}")).and_then(|r| r.get_value("Extension")).ok(),
        _ => None,
    };
    clean_name(&format!("{link}{}", x.filter(|x| x.starts_with('.')).unwrap_or_default()))
}

fn disposition(h: &str) -> Option<String> {
    let find = |key: &str| {
        let low = h.to_ascii_lowercase();
        let i = low.match_indices(key).map(|x| x.0).find(|i| *i == 0 || low[..*i].ends_with([' ', ';', '\t']))?;
        let v = h[i + key.len()..].trim_start().strip_prefix('=')?.trim_start();
        Some(if let Some(q) = v.strip_prefix('"') { q.split('"').next()? } else { v.split(';').next()?.trim() }.to_string())
    };
    if let Some(v) = find("filename*") {
        let mut p = v.splitn(3, '\'');
        if let (Some(set), Some(_), Some(name)) = (p.next(), p.next(), p.next()) {
            let raw: Vec<u8> = percent_encoding::percent_decode_str(name).collect();
            let set = encoding_rs::Encoding::for_label(set.as_bytes()).unwrap_or(encoding_rs::UTF_8);
            return Some(set.decode(&raw).0.into_owned()).filter(|n| !n.is_empty());
        }
    }
    find("filename").filter(|n| !n.is_empty())
}

/// One connection is enough for a small file; 16 fill a home link without tripping server limits.
fn auto(size: u64) -> usize {
    match size / MB {
        0..4 => 1,
        4..32 => 4,
        32..256 => 8,
        256..2048 => 12,
        _ => 16,
    }
}
/// More pieces than connections, so that a slow one does not leave the others idle at the end.
fn plan(size: u64, connections: usize) -> Vec<Piece> {
    let step = size.div_ceil(connections.max(1) as u64 * 4).max(MB / 2).max(size.div_ceil(96));
    (0..size.div_ceil(step)).map(|i| Piece { start: i * step, end: size.min((i + 1) * step), done: 0 }).collect()
}

fn category(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|x| x.1.to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "mp4" | "mkv" | "avi" | "mov" | "webm" | "wmv" | "flv" | "m4v" | "ts" => "Video",
        "mp3" | "flac" | "wav" | "aac" | "ogg" | "m4a" | "opus" | "wma" => "Music",
        "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "bz2" | "zst" => "Compressed",
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "epub" | "csv" | "odt" => "Documents",
        "exe" | "msi" | "msix" | "appx" | "dmg" | "apk" | "deb" | "rpm" | "iso" | "appimage" => "Programs",
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "svg" | "tif" | "tiff" | "avif" => "Images",
        _ => "Other",
    }
}

fn unique(dir: &Path, name: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let (stem, ext) = name.rfind('.').filter(|i| *i > 0).map_or((name, ""), |i| name.split_at(i));
    (0..).map(|i| dir.join(if i == 0 { name.to_string() } else { format!("{stem} ({i}){ext}") })).find(|p| !taken(p)).expect("numbers do not end")
}

fn minutes(s: &str) -> Option<u32> {
    let (h, m) = s.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}
/// Hours may cross midnight. Unreadable or equal hours mean always.
fn inside(now: u32, start: &str, stop: &str) -> bool {
    match (minutes(start), minutes(stop)) {
        (Some(a), Some(b)) if a < b => (a..b).contains(&now),
        (Some(a), Some(b)) if a > b => now >= a || now < b,
        _ => true,
    }
}

fn free_space(dir: &Path) -> Option<u64> {
    let mut n = 0;
    let d = windows::core::HSTRING::from(dir);
    unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(&d, Some(&mut n), None, None) }.ok().map(|_| n)
}

/// Icon and colour of a kind of file.
fn kind(name: &str) -> (&'static str, Color32) {
    match category(name) {
        "Video" => ("Film", P.violet),
        "Music" => ("Music", P.rose),
        "Compressed" => ("FileArchive", P.peach),
        "Documents" => ("FileText", P.sky),
        "Programs" => ("AppWindow", P.lime),
        "Images" => ("FileImage", P.teal),
        _ => ("File", P.soft),
    }
}
/// The name that the link itself gives.
fn name_in(u: &url::Url) -> String {
    clean_name(u.path_segments().and_then(|mut p| p.next_back()).unwrap_or_default())
}
/// The links in a pasted text, without the quotes and brackets around them, each one once.
fn links(text: &str) -> Vec<String> {
    let mut l: Vec<String> = vec![];
    for w in text.split(|c: char| c.is_whitespace() || matches!(c, '"' | '<' | '>')) {
        let Some(at) = ["http://", "https://"].iter().filter_map(|p| w.find(p)).min() else { continue };
        let w = w[at..].trim_end_matches([',', ';', '\'', '*', '.']);
        // a bracket that closes one of before the link is not part of it
        let w = if w.contains('(') { w } else { w.trim_end_matches(')') };
        let w = if w.contains('[') { w } else { w.trim_end_matches(']') };
        if check_url(w).is_ok() && !l.iter().any(|x| x == w) {
            l.push(w.into());
        }
    }
    l
}
/// How long it takes, in a few words.
fn lasts(secs: f64) -> String {
    match secs as u64 {
        n @ ..60 => format!("{n} s"),
        n @ 60..3600 => format!("{} min", n / 60),
        n => format!("{} h {} min", n / 3600, n % 3600 / 60),
    }
}

#[derive(Default)]
pub struct Downloads {
    e: Option<Arc<Engine>>,
    load: Job<Arc<Engine>>,
    urls: String,
    new: Item,
    set: Option<Settings>,
    msg: Option<Say>,
    /// When the button to paste was pressed: Windows says nothing for a clipboard without text.
    paste: Option<Instant>,
    dir: ui::Ask<PathBuf>,
    /// Free space of the folder of downloads.
    room: Job<Option<u64>>,
    free: Option<(PathBuf, Option<u64>)>,
    /// Waiting for a yes to delete what was half downloaded; `true` also takes it off the list.
    ask: Option<(u64, bool)>,
    /// The new address being typed for one that stopped, and what is wrong with it.
    link: Option<(u64, String, Option<Say>)>,
}

/// From here on a list is a long one.
const LONG: usize = 60;

/// What was clicked on a line.
enum Do {
    Pause,
    Resume,
    Link,
    Cancel { forget: bool },
}

impl Downloads {
    fn open(&mut self, ctx: &egui::Context) {
        let c = ctx.clone();
        self.load.start(ctx, move || Engine::open(settings::data_dir().join("downloads.json"), &settings::electron_dir(), move || c.request_repaint_of(egui::ViewportId::ROOT)));
    }

    fn add(&mut self) {
        let e = self.e.clone().expect("loaded");
        let urls: Vec<String> = self.urls.split_whitespace().map(Into::into).collect();
        let one = urls.len() == 1;
        let mut bad = vec![];
        for u in urls {
            let mut i = Item { url: u.clone(), ..self.new.clone() };
            if !one {
                i.name.clear();
                i.sha256.clear();
            }
            if let Err(m) = e.add(i) {
                bad.push((u, m));
            }
        }
        if bad.is_empty() {
            self.new.name.clear();
            self.new.sha256.clear();
        }
        // the ones refused stay in the box to be corrected
        self.urls = bad.iter().map(|b| b.0.as_str()).collect::<Vec<_>>().join("\n");
        self.msg = bad.into_iter().next().map(|(u, m)| Say::new(format!("{} {u}", m.pt), format!("{} {u}", m.en)));
    }

    /// A link pasted anywhere on the page goes to the field.
    fn pasted(&mut self, ui: &Ui) {
        if self.paste.is_some_and(|p| p.elapsed() > Duration::from_millis(400)) {
            self.paste = None;
            self.msg = Some(say!("Não há nenhum link copiado.", "There is no link copied."));
        }
        if ui.ctx().text_edit_focused() || self.ask.is_some() || self.link.is_some() {
            return;
        }
        let Some(text) = ui.input(|i| i.events.iter().find_map(|e| if let egui::Event::Paste(s) = e { Some(s.clone()) } else { None })) else { return };
        let l = links(&text);
        if l.is_empty() {
            self.paste = self.paste.map(|_| Instant::now() - Duration::from_secs(1)); // said on the next frame, when it was asked for
            ui.ctx().request_repaint();
            return;
        }
        (self.paste, self.msg) = (None, None);
        let mut all: Vec<String> = self.urls.split_whitespace().map(Into::into).collect();
        l.into_iter().for_each(|u| if !all.contains(&u) { all.push(u) });
        self.urls = all.join("\n");
    }

    /// The field of links, what was recognized in it, and the one main button.
    fn field(&mut self, ui: &mut Ui, t: &I18n, e: &Engine, items: &[Item]) {
        let empty = self.urls.trim().is_empty();
        let mut go = false;
        ui::card(ui, |ui| {
            if items.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.add_space(16.0);
                    ui::glyph(ui, "Download", ui::here(ui.ctx()).tint, 76.0);
                    ui.add_space(8.0);
                    ui.label(RichText::new(t.tx("Cole um link e baixe", "Paste a link and download")).font(theme::display(20.0)).color(P.strong));
                    ui.label(RichText::new(t.tx("O arquivo vem em várias partes ao mesmo tempo, e continua de onde parou.", "The file comes in several parts at once, and goes on from where it stopped.")).color(P.muted));
                    ui.add_space(14.0);
                });
            }
            ui.horizontal_top(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    ui.spacing_mut().button_padding.y = 10.0;
                    if empty {
                        if ui::go(ui, "Clipboard", t.tx("Colar link", "Paste link"), true).clicked() {
                            (self.paste, self.msg) = (Some(Instant::now()), None);
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                            ui.ctx().request_repaint_after(Duration::from_millis(450));
                        }
                    } else {
                        go = ui::go(ui, "Download", t.t("downloads.start"), true).clicked();
                    }
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        let rows = self.urls.lines().count().clamp(1, 6);
                        let enter = egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::Enter);
                        let r = egui::ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
                            ui.add(TextEdit::multiline(&mut self.urls).font(theme::mono(13.0)).hint_text(t.tx("https://  ou vários, um por linha", "https://  or several, one per line")).desired_rows(rows).desired_width(f32::INFINITY).margin(egui::Margin { left: 38, right: 10, top: 10, bottom: 10 }).return_key(enter))
                        }).inner;
                        crate::named(&r, t.t("downloads.addLabel"));
                        ui::icon_at(ui, "Link", pos2(r.rect.left() + 20.0, r.rect.top() + 18.0), 15.0, if r.has_focus() { P.corona } else { P.muted });
                        go |= !empty && r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift);
                        if r.changed() {
                            self.msg = None;
                        }
                    });
                });
            });
            if let Some(m) = &self.msg {
                ui.label(RichText::new(m.of(t)).color(P.bad));
            }
            if empty {
                if items.is_empty() {
                    ui.add_space(8.0);
                }
                return;
            }
            self.seen(ui, t, items);
            self.more(ui, t, e);
        });
        if go {
            self.add();
        }
    }

    /// What the links in the field are.
    fn seen(&self, ui: &mut Ui, t: &I18n, items: &[Item]) {
        const FEW: usize = 5;
        ui.add_space(4.0);
        for w in self.urls.split_whitespace().take(FEW) {
            ui.horizontal(|ui| match check_url(w) {
                Ok(u) => {
                    let name = name_in(&u);
                    let (icon, tint) = kind(&name);
                    ui::icon(ui, icon, 16.0, tint);
                    if items.iter().any(|i| i.url == u.as_str()) {
                        ui::badge(ui, t.tx("já está na lista", "already in the list"), P.warn);
                    }
                    ui.label(RichText::new(u.host_str().unwrap_or_default()).size(12.0).color(P.muted));
                    // a link without a name in it: the server will say
                    let name = if u.path().ends_with('/') || !name.contains('.') { t.tx("o nome vem do servidor", "the name comes from the server") } else { &name };
                    ui.add(egui::Label::new(RichText::new(name).color(P.strong)).truncate());
                }
                Err(m) => {
                    ui::icon(ui, "AlertTriangle", 16.0, P.warn);
                    ui.add(egui::Label::new(RichText::new(format!("{} {w}", m.of(t))).color(P.warn)).truncate());
                }
            });
        }
        let all = self.urls.split_whitespace().count();
        if all > FEW {
            ui::help(ui, &t.tx("e mais {n}", "and {n} more").replace("{n}", &(all - FEW).to_string()));
        }
    }

    fn more(&mut self, ui: &mut Ui, t: &I18n, e: &Engine) {
        ui::fold(t.tx("Mais opções", "More options")).show(ui, |ui| {
            let one = self.urls.split_whitespace().count() <= 1;
            let max = lock(&e.s).d.settings.max_connections;
            let auto = t.t("downloads.auto").to_string();
            let i = &mut self.new;
            ui::grid(ui, 300.0, 3, |ui, n| {
                let (label, text, hint, on) = match n {
                    0 => (t.tx("Nome do arquivo", "File name"), &mut i.name, t.tx("o do servidor", "the one of the server"), one),
                    1 => ("SHA-256", &mut i.sha256, t.tx("para conferir no fim", "to check at the end"), one),
                    _ => ("Referer", &mut i.referer, t.tx("página de onde o link veio", "page the link came from"), true),
                };
                let l = ui.label(RichText::new(label).size(12.0).color(P.muted));
                ui.add_enabled(on, TextEdit::singleline(text).hint_text(hint).desired_width(f32::INFINITY).margin(7)).labelled_by(l.id).on_disabled_hover_text(t.tx("Só com um link", "Only with one link"));
            });
            ui.horizontal(|ui| {
                let l = ui.label(RichText::new(t.t("downloads.connections")).size(12.0).color(P.muted));
                ui.add(DragValue::new(&mut i.connections).range(0..=max).custom_formatter(move |v, _| if v == 0.0 { auto.clone() } else { v.to_string() })).labelled_by(l.id);
                ui.add_space(12.0);
                let l = ui.label(RichText::new(t.tx("Limite de velocidade", "Speed limit")).size(12.0).color(P.muted));
                limit(ui, t, &mut i.limit_kb).labelled_by(l.id);
            });
        });
    }

    /// Where the files go and how: the first thing to know, before anything was downloaded.
    fn first(&mut self, ui: &mut Ui, t: &I18n, set: &Settings) {
        let room = self.free.as_ref().and_then(|f| f.1).map_or(String::new(), |f| format!("{}  ·  ", t.tx("{n} livres", "{n} free").replace("{n}", &t.bytes(f as f64))));
        let folder = set.download_dir.components().rev().take(2).map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>();
        let folder = folder.into_iter().rev().collect::<Vec<_>>().join("\\");
        let speed = if set.limit_kb == 0 { t.tx("Sem limite de velocidade", "No speed limit").to_string() } else { format!("{} {}/s", t.tx("Até", "Up to"), t.bytes(set.limit_kb as f64 * 1024.0)) };
        let hours = if set.schedule.enabled { format!("{} {} - {}", t.tx("Só das", "Only"), set.schedule.start, set.schedule.stop) } else { t.tx("A qualquer hora", "At any time").into() };
        let cells = [
            ("FolderOpen", folder, format!("{room}{}", t.tx("trocar a pasta", "change the folder"))),
            ("Gauge", speed, t.tx("limitar para não pesar na rede", "limit it to spare the network").into()),
            ("Clock", hours, t.tx("escolher um horário", "choose the hours").into()),
        ];
        ui::grid(ui, 270.0, cells.len(), |ui, n| {
            let (icon, title, line) = &cells[n];
            if ui::tile(ui, icon, ui::here(ui.ctx()).tint, title, line, None).clicked() {
                self.set = Some(set.clone());
                if n == 0 {
                    self.choose(ui.ctx());
                }
            }
        });
    }
    fn choose(&mut self, ctx: &egui::Context) {
        self.dir.open(ctx, |d| d.pick_folder());
    }

    fn settings(&mut self, ui: &mut Ui, t: &I18n, e: &Engine) {
        if let Some(d) = self.dir.poll() {
            // the settings may have been closed with the choice still open
            self.set.iter_mut().for_each(|s| s.download_dir = d.clone());
            e.edit(|s| s.d.settings.download_dir = d);
        }
        let Some(mut set) = self.set.clone() else { return };
        let before = set.clone();
        let mut close = false;
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui::at_right(ui, |ui| close = ui::icon_button(ui, "X", t.tx("Fechar os ajustes", "Close the settings")).clicked());
                ui::section(ui, t.tx("Ajustes", "Settings"));
            });
            ui.spacing_mut().item_spacing.y = 12.0;
            let room = self.free.as_ref().filter(|f| f.0 == set.download_dir).and_then(|f| f.1).map_or(String::new(), |f| format!("  ·  {}", t.tx("{n} livres", "{n} free").replace("{n}", &t.bytes(f as f64))));
            ui::setting(ui, "FolderOpen", t.tx("Pasta", "Folder"), &format!("{}{room}", set.download_dir.display()), |ui| {
                if ui::act(ui, "FolderOpen", t.t("downloads.choose"), !self.dir.running()).clicked() {
                    self.choose(ui.ctx());
                }
            });
            ui::setting(ui, "Gauge", t.tx("Limite de velocidade", "Speed limit"), t.tx("Para todos os downloads juntos.", "For all downloads together."), |ui| limit(ui, t, &mut set.limit_kb));
            ui::setting(ui, "Clock", t.tx("Baixar só em um horário", "Download only at certain hours"), t.tx("Fora dele os downloads esperam. O DarkHub precisa estar aberto, mesmo que só perto do relógio.", "Outside them downloads wait. DarkHub must be open, even if only near the clock."), |ui| {
                ui::switch(ui, &mut set.schedule.enabled, t.t("downloads.schedule"));
                if set.schedule.enabled {
                    for (h, name) in [(&mut set.schedule.stop, t.tx("Até", "Until")), (&mut set.schedule.start, t.tx("Das", "From"))] {
                        let color = if minutes(h).is_some() { P.text } else { P.bad };
                        let r = ui.add(TextEdit::singleline(h).font(theme::mono(12.5)).desired_width(46.0).margin(7).text_color(color));
                        crate::named(&r, name);
                        ui.label(RichText::new(name).color(P.muted));
                    }
                }
            });
            if set.schedule.enabled && (minutes(&set.schedule.start).is_none() || minutes(&set.schedule.stop).is_none()) {
                ui.label(RichText::new(t.tx("Use horas como 01:00 e 07:00.", "Use hours like 01:00 and 07:00.")).color(P.bad));
            }
            ui::setting(ui, "Folder", t.tx("Uma pasta para cada tipo", "A folder for each kind"), t.tx("Vídeos, músicas, documentos, compactados...", "Videos, music, documents, archives..."), |ui| ui::switch(ui, &mut set.organize_by_category, t.t("downloads.organize")));
            ui::setting(ui, "Layers", t.tx("Downloads ao mesmo tempo", "Downloads at the same time"), t.tx("Os outros esperam na fila.", "The others wait in the queue."), |ui| ui.add(DragValue::new(&mut set.max_concurrent).range(1..=10)));
            ui::fold(t.tx("Conexões e tentativas", "Connections and tries")).show(ui, |ui| {
                let auto = t.t("downloads.auto").to_string();
                ui::setting(ui, "Download", t.tx("Conexões por arquivo", "Connections per file"), t.tx("Automático: de 1 a 16, pelo tamanho do arquivo.", "Automatic: from 1 to 16, by the size of the file."), |ui| ui.add(DragValue::new(&mut set.default_connections).range(0..=set.max_connections).custom_formatter(move |v, _| if v == 0.0 { auto.clone() } else { v.to_string() })));
                ui::setting(ui, "TrendingUp", t.tx("Máximo de conexões por arquivo", "Most connections per file"), t.tx("Alguns servidores bloqueiam quem abre muitas.", "Some servers block those who open many."), |ui| ui.add(DragValue::new(&mut set.max_connections).range(1..=64)));
                ui::setting(ui, "RefreshCw", t.tx("Tentativas quando falha", "Tries after a failure"), "", |ui| ui.add(DragValue::new(&mut set.retries).range(0..=20)));
            });
        });
        if set != before {
            let s = set.clone();
            e.edit(|x| {
                // half an hour typed ("0" of "07:00") would count as no hours at all, and everything would start now
                let old = std::mem::replace(&mut x.d.settings, s).schedule;
                let new = &mut x.d.settings.schedule;
                if new.enabled && (minutes(&new.start).is_none() || minutes(&new.stop).is_none()) {
                    *new = old;
                }
            });
        }
        self.set = (!close).then_some(set);
    }

    /// Everything that is coming, together.
    fn total(&self, ui: &mut Ui, t: &I18n, e: &Engine, items: &[Item], rates: &[f32]) {
        let n = |s: St| items.iter().filter(|i| i.status == s).count();
        let (run, wait, held) = (n(St::Downloading), n(St::Queued), n(St::Paused) + n(St::Error));
        if run + wait + held == 0 {
            return;
        }
        ui::card(ui, |ui| ui.horizontal(|ui| {
            ui::at_right(ui, |ui| {
                if run + wait > 0 && ui::act(ui, "Pause", t.t("downloads.pauseAll"), true).clicked() {
                    e.pause(None);
                }
                if held > 0 && ui::act(ui, "Play", t.t("downloads.resumeAll"), true).clicked() {
                    e.resume(None);
                }
            });
            let speed: f64 = items.iter().filter(|i| i.status == St::Downloading).map(|i| i.speed).sum::<f64>() + 0.0; // the sum of nothing is -0
            ui.allocate_ui(vec2(216.0, 46.0), |ui| ui.vertical(|ui| {
                ui.set_width(216.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(RichText::new(if run > 0 { format!("{}/s", t.bytes(speed)) } else { t.tx("Parado", "Stopped").into() }).font(theme::mono(21.0)).color(P.strong));
                let parts = [(run, t.tx("baixando", "downloading")), (wait, t.tx("na fila", "queued")), (held, t.tx("parados", "stopped"))];
                ui.add(egui::Label::new(RichText::new(parts.iter().filter(|p| p.0 > 0).map(|p| format!("{} {}", p.0, p.1)).collect::<Vec<_>>().join("  ·  ")).size(12.0).color(P.muted)).truncate());
            }));
            let wide = ui.available_width() - 10.0;
            if run > 0 && wide > 100.0 {
                let (r, resp) = ui.allocate_exact_size(vec2(wide, 44.0), Sense::hover());
                let top = rates.iter().copied().fold(1.0, f32::max);
                dh_core::chart::spark(ui, r.shrink2(vec2(0.0, 2.0)), rates, top * 1.1, part::net());
                let text = format!("{}: {}/s", t.tx("Maior velocidade", "Highest speed"), t.bytes(f64::from(top)));
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &text));
                resp.on_hover_text(text);
            }
        }));
    }

    /// One line of the list. In a long one, what is far from sight only takes its room: thousands of finished files would make
    /// the window slow.
    fn row(&self, ui: &mut Ui, t: &I18n, i: &Item, outside: bool, long: bool) -> Option<Do> {
        // what changes the height of a line
        let kind = egui::Id::unique(("download line", i.page && i.status == St::Completed, i.live()));
        let at = egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), ui.data(|d| d.get_temp(kind)).unwrap_or(0.0)));
        if long && at.height() > 0.0 && !ui.is_rect_visible(at.expand(300.0)) {
            ui.allocate_space(at.size());
            return None;
        }
        let r = ui.push_id(i.id, |ui| self.item(ui, t, i, outside));
        ui.data_mut(|d| d.insert_temp(kind, r.response.rect.height()));
        r.inner
    }
    /// One download, and what was clicked on it.
    fn item(&self, ui: &mut Ui, t: &I18n, i: &Item, outside: bool) -> Option<Do> {
        let mut what = None;
        let done = i.done();
        let part = (i.size > 0).then(|| (done as f64 / i.size as f64).clamp(0.0, 1.0));
        let (icon, tint) = kind(&i.name);
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui::at_right(ui, |ui| {
                    let more = ui::icon_button(ui, "MoreVertical", &format!("{}: {}", t.tx("Mais ações", "More actions"), i.name));
                    if let Some(m) = egui::Popup::menu(&more).show(|ui| self.menu(ui, t, i)) {
                        what = m.inner;
                    }
                    let button = |ui: &mut Ui, icon, name: &str| ui::icon_button(ui, icon, &format!("{name}: {}", i.name)).clicked();
                    match i.status {
                        St::Queued | St::Downloading => if button(ui, "Pause", t.t("downloads.pause")) {
                            what = Some(Do::Pause);
                        },
                        St::Paused => if button(ui, "Play", t.t("downloads.resume")) {
                            what = Some(Do::Resume);
                        },
                        St::Error | St::Canceled => if button(ui, "RefreshCw", t.tx("Tentar de novo", "Try again")) {
                            what = Some(Do::Resume);
                        },
                        St::Completed => if let Some(f) = &i.file {
                            if button(ui, "FolderOpen", t.t("downloads.showInFolder")) {
                                sys::show_in_folder(f);
                            }
                            let open = ui::small(ui, t.tx("Abrir", "Open"));
                            crate::named(&open, &format!("{} {}", t.tx("Abrir", "Open"), i.name));
                            if open.clicked() {
                                sys::open_path(f);
                            }
                        },
                    }
                    match (i.status, part) {
                        (St::Downloading | St::Paused, Some(p)) => _ = ui.label(RichText::new(format!("{}%", t.num((p * 100.0).floor(), 0))).font(theme::mono(17.0)).color(if i.status == St::Paused { P.soft } else { P.strong })),
                        (St::Downloading, None) => _ = ui::spinner(ui),
                        _ => {}
                    }
                    let state = match i.status {
                        St::Queued if outside => Some((t.tx("espera o horário", "waits for the hours"), P.soft)),
                        St::Queued => Some((t.tx("na fila", "in the queue"), P.soft)),
                        St::Paused => Some((t.tx("pausado", "paused"), P.warn)),
                        St::Error => Some((t.tx("não baixou", "failed"), P.bad)),
                        St::Canceled => Some((t.tx("cancelado", "cancelled"), P.soft)),
                        St::Completed if i.page => Some((t.tx("é uma página da web", "is a web page"), P.warn)),
                        St::Completed if !i.sha256.is_empty() => Some((t.tx("SHA-256 confere", "SHA-256 matches"), P.ok)),
                        _ => None,
                    };
                    if let Some((s, c)) = state {
                        ui::badge(ui, s, c);
                    }
                });
                ui::glyph(ui, icon, tint, 40.0);
                ui.add_space(4.0);
                ui::lines(ui, &i.name, &self.line(t, i, done));
            });
            if i.live() {
                ui.add_space(3.0);
                bar(ui, i, done, tint);
            }
            if i.page && i.status == St::Completed {
                ui::notice(ui, P.warn, t.tx("O link pode pedir login ou abrir a página do download: abra-o no navegador e copie o link do arquivo.", "The link may ask for a login or open the download page: open it in the browser and copy the link of the file."));
            }
        });
        what
    }

    /// A link that expired, changed for a new one of the same file.
    fn relink(&mut self, ui: &Ui, t: &I18n, e: &Engine, items: &[Item]) {
        let Some((id, mut url, mut bad)) = self.link.take() else { return };
        let Some(i) = items.iter().find(|i| i.id == id && matches!(i.status, St::Paused | St::Error)) else { return };
        let m = ui::modal(ui.ctx(), egui::Id::unique("downloads-link")).show(ui.ctx(), |ui| {
            ui.set_width(480.0);
            ui::section(ui, t.tx("Trocar o link", "Change the link"));
            ui.add(egui::Label::new(RichText::new(&i.name).color(P.strong)).truncate());
            ui.label(t.tx("Cole um link novo do mesmo arquivo. O download continua de onde parou; se o arquivo for outro, começa do zero.", "Paste a new link of the same file. The download goes on from where it stopped; if it is another file, it starts over."));
            let r = crate::hinted(ui, TextEdit::singleline(&mut url).font(theme::mono(12.5)).desired_width(f32::INFINITY).margin(8), "https://");
            crate::named(&r, t.tx("Link novo", "New link"));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.memory(|m| m.focused().is_none()) && !enter {
                r.request_focus();
            }
            if r.changed() {
                bad = None;
            }
            if let Some(m) = &bad {
                ui.label(RichText::new(m.of(t)).color(P.bad));
            }
            ui.add_space(8.0);
            let some = !url.trim().is_empty();
            ui.horizontal(|ui| (ui::primary(ui, t.tx("Continuar", "Go on"), some).clicked() || enter && some, ui::button(ui, t.tx("Cancelar", "Cancel"), true).clicked())).inner
        });
        if m.inner.0 {
            match e.relink(id, &url) {
                Ok(()) => return,
                Err(x) => bad = Some(x),
            }
        } else if m.inner.1 || m.should_close() {
            return;
        }
        self.link = Some((id, url, bad));
    }

    /// How far it is, or why it stopped.
    fn line(&self, t: &I18n, i: &Item, done: u64) -> String {
        let size = |b: u64| t.bytes(b as f64);
        let host = check_url(&i.url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default();
        let sofar = if i.size > 0 { format!("{} {} {}", size(done), t.tx("de", "of"), size(i.size)) } else { size(done) };
        let mut l = match (i.status, &i.error) {
            (St::Error, Some(e)) => vec![e.of(t).to_string()],
            (St::Downloading, Some(e)) => vec![format!("{} {}", e.of(t), t.tx("Tentando de novo...", "Trying again..."))],
            (St::Downloading, _) if i.size > 0 && done >= i.size && !i.sha256.is_empty() => vec![t.tx("Conferindo o arquivo com o SHA-256...", "Checking the file against the SHA-256...").into()],
            (St::Downloading, _) if done == 0 => vec![t.tx("Ligando ao servidor...", "Connecting to the server...").into()],
            (St::Downloading, _) => {
                let mut l = vec![sofar, format!("{}/s", size(i.speed as u64))];
                if i.speed > 1.0 && i.size > done {
                    l.push(t.tx("falta {n}", "{n} left").replace("{n}", &lasts((i.size - done) as f64 / i.speed)));
                }
                if !i.resumable {
                    l.push(t.tx("se parar, começa do zero", "starts over if it stops").into());
                }
                return l.join("  ·  ");
            }
            (St::Paused | St::Queued, _) if done > 0 => vec![sofar],
            (St::Completed, _) => vec![size(i.size)],
            _ => vec![],
        };
        l.push(host);
        l.join("  ·  ")
    }

    fn menu(&self, ui: &mut Ui, t: &I18n, i: &Item) -> Option<Do> {
        let mut what = None;
        ui.spacing_mut().item_spacing.y = 2.0;
        let item = |ui: &mut Ui, icon, text: &str| crate::menu_item(ui, icon, text, true);
        if item(ui, "Copy", t.tx("Copiar o link", "Copy the link")) {
            ui.ctx().copy_text(i.url.clone());
        }
        if item(ui, "ExternalLink", t.tx("Abrir o link no navegador", "Open the link in the browser")) {
            sys::open_url(&i.url);
        }
        if matches!(i.status, St::Paused | St::Error) && item(ui, "Link", t.tx("Trocar o link e continuar", "Change the link and go on")) {
            what = Some(Do::Link);
        }
        if matches!(i.status, St::Queued | St::Downloading | St::Paused) && item(ui, "XCircle", t.tx("Cancelar e apagar a parte baixada", "Cancel and delete what came")) {
            what = Some(Do::Cancel { forget: false });
        }
        let off = if i.status == St::Completed { t.tx("Tirar da lista (o arquivo fica)", "Remove from the list (keeps the file)") } else { t.tx("Tirar da lista", "Remove from the list") };
        if item(ui, "Trash2", off) {
            what = Some(Do::Cancel { forget: true });
        }
        what
    }
}

/// A limit in KB/s; 0 is none.
fn limit(ui: &mut Ui, t: &I18n, kb: &mut u64) -> egui::Response {
    let none = t.tx("sem limite", "no limit").to_string();
    ui.add(DragValue::new(kb).range(0..=10_000_000).speed(50.0).custom_formatter(move |v, _| if v == 0.0 { none.clone() } else { format!("{v} KB/s") }).custom_parser(|s| s.trim().trim_end_matches(|c: char| !c.is_ascii_digit()).parse().ok().or(Some(0.0))))
}

/// How far it is; each piece fills on its own.
fn bar(ui: &mut Ui, i: &Item, done: u64, tint: Color32) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ProgressIndicator, true, if i.size > 0 { format!("{}%", done * 100 / i.size) } else { String::new() }));
    let p = ui.painter();
    p.rect_filled(r, 3.0, P.line);
    if i.size == 0 {
        return;
    }
    let tint = if i.status == St::Downloading { tint } else { tint.gamma_multiply(0.45) };
    let at = |b: u64| r.left() + r.width() * (b as f64 / i.size as f64) as f32;
    let all = [Piece { start: 0, end: i.size, done }];
    for x in if i.pieces.is_empty() { &all[..] } else { &i.pieces } {
        p.rect_filled(egui::Rect::from_x_y_ranges(at(x.start)..=at(x.start + x.done), r.y_range()), 1.5, tint);
    }
}

impl dh_core::Page for Downloads {
    /// What was in the queue goes on when the app opens.
    fn start(&mut self, ctx: &egui::Context) {
        self.open(ctx);
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        match self.load.poll() {
            Some(Ok(e)) => self.e = Some(e),
            _ if self.e.is_none() && !self.load.running() => self.open(ui.ctx()),
            _ => {}
        }
        let Some(e) = self.e.clone() else {
            ui::head(ui, t, |_| {});
            ui::skeleton(ui, vec2(ui.available_width(), 72.0));
            ui::waiting(ui, t, None, 3, 78.0);
            return;
        };
        let (items, set, rates, outside, save_error) = {
            let s = lock(&e.s);
            (s.d.items.clone(), s.d.settings.clone(), s.rates.clone(), !s.inside, s.save_error.clone())
        };
        if let Some(r) = self.room.poll() {
            self.free = self.free.take().map(|f| (f.0, r.ok().flatten()));
        }
        if self.free.as_ref().is_none_or(|f| f.0 != set.download_dir) && !self.room.running() {
            let d = set.download_dir.clone();
            self.free = Some((d.clone(), None));
            // the folder may not be there yet: the nearest one that is has the same drive
            self.room.start(ui.ctx(), move || d.ancestors().find_map(free_space));
        }
        ui::head(ui, t, |ui| {
            if ui::act(ui, "SlidersHorizontal", t.tx("Ajustes", "Settings"), true).clicked() {
                self.set = if self.set.is_some() { None } else { Some(set.clone()) };
            }
            if ui::act(ui, "FolderOpen", t.tx("Abrir a pasta", "Open the folder"), true).clicked() {
                sys::open_folder(&set.download_dir);
            }
        });
        self.pasted(ui);
        self.settings(ui, t, &e);
        self.field(ui, t, &e, &items);
        if let Some(m) = save_error {
            ui::notice(ui, P.bad, m.of(t));
        }
        if items.is_empty() {
            return if self.set.is_none() { self.first(ui, t, &set) };
        }
        if outside && items.iter().any(|i| i.status == St::Queued) {
            ui::notice(ui, P.warn, &t.tx("Fora do horário escolhido: os downloads começam às {n}.", "Outside the chosen hours: downloads start at {n}.").replace("{n}", &set.schedule.start));
        }
        self.total(ui, t, &e, &items, &rates);
        let (mut what, long) = (None, items.len() > LONG);
        let (over, open): (Vec<_>, Vec<_>) = items.iter().rev().partition(|i| matches!(i.status, St::Completed | St::Canceled));
        for i in &open {
            what = self.row(ui, t, i, outside, long).map(|w| (i.id, w)).or(what);
        }
        if !over.is_empty() {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui::at_right(ui, |ui| if ui::act(ui, "Eraser", t.tx("Limpar a lista", "Clear the list"), true).on_hover_text(t.tx("Os arquivos continuam na pasta.", "The files stay in the folder.")).clicked() {
                    e.edit(|s| s.d.items.retain(|i| !matches!(i.status, St::Completed | St::Canceled)));
                });
                ui::section(ui, t.tx("Prontos", "Finished"));
            });
        }
        for i in &over {
            what = self.row(ui, t, i, outside, long).map(|w| (i.id, w)).or(what);
        }
        match what {
            Some((id, Do::Pause)) => e.pause(Some(id)),
            Some((id, Do::Resume)) => e.resume(Some(id)),
            Some((id, Do::Link)) => self.link = Some((id, String::new(), None)),
            Some((id, Do::Cancel { forget })) => {
                if items.iter().any(|i| i.id == id && i.status != St::Completed && i.done() > 0) {
                    self.ask = Some((id, forget));
                } else {
                    e.cancel(id, forget);
                }
            }
            None => {}
        }
        if items.iter().any(|i| i.status == St::Downloading) {
            ui.ctx().request_repaint_after(MOVES);
        }
        self.relink(ui, t, &e, &items);
        if let Some((id, forget)) = self.ask {
            let Some(i) = items.iter().find(|i| i.id == id && i.status != St::Completed) else {
                self.ask = None;
                return;
            };
            let text = format!("{}: {}", i.name, t.tx("{n} já baixados serão apagados. Para continuar depois, use Pausar.", "{n} already downloaded will be deleted. To go on later, use Pause.").replace("{n}", &t.bytes(i.done() as f64)));
            if let Some(yes) = ui::confirm(ui.ctx(), t, "downloads-cancel", t.tx("Apagar o que já foi baixado?", "Delete what was already downloaded?"), &text, t.tx("Apagar", "Delete")) {
                self.ask = None;
                if yes {
                    e.cancel(id, forget);
                }
            }
        }
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        let s = self.e.as_ref()?.s.try_lock().ok()?;
        (!s.tasks.is_empty()).then(|| (format!("{} {}", s.tasks.len(), t.tx("baixando", "downloading")), P.corona))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    #[test]
    fn names_and_plans() {
        assert_eq!(clean_name("..%2F..%2Fwin%3Aini"), "win_ini");
        assert_eq!(clean_name("con.txt"), "_con.txt");
        assert_eq!(clean_name("COM1"), "_COM1");
        assert_eq!(clean_name("foto\u{202e}gpj.exe"), "fotogpj.exe");
        assert_eq!(clean_name(" .. "), "download");
        assert_eq!(clean_name("a%"), "a%");
        assert_eq!([clean_name("com¹.txt"), clean_name("CONIN$"), clean_name("common.txt")], ["_com¹.txt", "_CONIN$", "common.txt"]);
        assert!(!clean_name(&("x".repeat(179) + " y".repeat(9).as_str())).ends_with(' '), "Windows drops it, and the file would be another");
        assert!(clean_name(&("ã".repeat(300) + ".tar")).ends_with("ã.tar") && clean_name(&"x".repeat(300)).len() == 180);
        assert_eq!(disposition("attachment; filename=\"a b.zip\"").as_deref(), Some("a b.zip"));
        assert_eq!(disposition("attachment; filename=x.zip; filename*=UTF-8''ol%C3%A1.zip").as_deref(), Some("olá.zip"));
        assert_eq!(disposition("attachment; filename*=iso-8859-1'en'ol%E1").as_deref(), Some("olá"));
        assert_eq!(disposition("inline"), None);
        for (size, n) in [(1, 1), (MB, 4), (100 * MB + 7, 8), (5 << 40, 16)] {
            let p = plan(size, n);
            assert!(p.len() <= 96 && p[0].start == 0 && p.last().unwrap().end == size, "{size}");
            assert!(p.windows(2).all(|w| w[0].end == w[1].start));
        }
        assert!(plan(0, 4).is_empty());
        assert_eq!((name_in(&check_url("https://a/b/c%20d.zip?x=1").unwrap()), kind("c d.ZIP").0, kind("x").0), ("c d.zip".into(), "FileArchive", "File"));
        assert_eq!((auto(0), auto(5 * MB), auto(3000 * MB)), (1, 4, 16));
        assert_eq!(unique(Path::new("d"), "a.zip", |p| p.ends_with("a.zip")), Path::new("d").join("a (1).zip"));
        assert!(inside(1430, "23:00", "07:00") && inside(10, "23:00", "07:00") && !inside(720, "23:00", "07:00"));
        assert!(!inside(420, "01:00", "07:00") && inside(5, "x", "07:00"));
        assert!(check_url("file:///c:/x").is_err() && check_url("javascript:1").is_err() && check_url("https://a/b").is_ok());
        let th = Throttle::default();
        assert_eq!(th.take(1000, 1000), Duration::ZERO);
        assert!(th.take(1000, 1000) > Duration::from_millis(900));
        assert_eq!((th.take(1000, 0), th.take(1000, 1000)), (Duration::ZERO, Duration::ZERO), "another limit counts from now on");
    }

    #[test]
    fn what_ended_is_told_together() {
        let n = |s: &str, bad: bool| (s.to_string(), bad.then(|| say!("caiu", "it fell")));
        let en = |l: &[_]| { let (a, b) = told(l); (a.en, b.en) };
        assert_eq!(en(&[n("a.zip", false)]), ("Download finished".into(), "a.zip".into()));
        assert_eq!(en(&[n("a.zip", true)]), ("The download stopped".into(), "a.zip: it fell".into()));
        assert_eq!(en(&[n("a", false), n("b", false)]), ("2 downloads finished".into(), "a, b".into()));
        assert_eq!(told(&[n("a", false), n("b", true), n("c", true)]).0.pt, "1 download pronto, 2 com erro");
    }

    #[test]
    fn it_is_drawn_again_only_while_something_moves() {
        let l = lab("pace");
        let mut p = Downloads { e: Some(l.1.clone()), ..Default::default() };
        let it = |id, status| Item { id, status, size: 9 * MB, got: MB, name: "a.zip".into(), url: "http://127.0.0.1:9/a.zip".into(), ..Default::default() };
        l.1.edit(|s| s.d.items = vec![it(1, St::Paused), it(2, St::Completed)]);
        assert!(crate::pace(&mut p) > Duration::from_secs(5), "nothing moves");
        l.1.edit(|s| s.d.items.push(it(3, St::Downloading)));
        let d = crate::pace(&mut p);
        assert!((Duration::from_millis(100)..=MOVES).contains(&d), "{d:?}");
    }
    #[test]
    fn links_in_a_pasted_text() {
        let l = links("veja (https://a.com/x.zip), <http://b.com/w_(1).pdf> \"https://a.com/x.zip\" [y](https://c.com/z)\nftp://d/e site.com file:///c:/x https:// ");
        assert_eq!(l, ["https://a.com/x.zip", "http://b.com/w_(1).pdf", "https://c.com/z"]);
        assert!(links("nada aqui").is_empty());
    }

    /// A small web server of the test, on 127.0.0.1 only. `drops`: how many answers are cut in the middle.
    struct Web {
        port: u16,
        asked: Arc<Mutex<Vec<String>>>,
        drops: Arc<AtomicU64>,
        /// The one that is cut stays open, and nothing more comes.
        hold: Arc<AtomicBool>,
        /// Where a range begins, and how many times it is refused with a 503.
        full: Arc<Mutex<Vec<(usize, u32)>>>,
    }
    fn web(data: Vec<u8>, ranges: bool) -> Web {
        serve(TcpListener::bind("127.0.0.1:0").unwrap(), data, ranges, "application/octet-stream")
    }
    fn serve(l: TcpListener, data: Vec<u8>, ranges: bool, kind: &'static str) -> Web {
        let w = Web { port: l.local_addr().unwrap().port(), asked: Default::default(), drops: Default::default(), hold: Default::default(), full: Default::default() };
        let (asked, drops, hold, full, data) = (w.asked.clone(), w.drops.clone(), w.hold.clone(), w.full.clone(), Arc::new(data));
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let (asked, drops, hold, full, data) = (asked.clone(), drops.clone(), hold.clone(), full.clone(), data.clone());
                std::thread::spawn(move || {
                    let mut b = vec![0; 8192];
                    let n = c.read(&mut b).unwrap_or(0);
                    let req = String::from_utf8_lossy(&b[..n]).to_lowercase();
                    lock(&asked).push(req.clone());
                    let range = req.lines().find_map(|l| l.strip_prefix("range: bytes=")).filter(|_| ranges).and_then(|r| r.trim().split_once('-')).map(|(a, b)| (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap()));
                    if range.is_some_and(|r| lock(&full).iter_mut().find(|f| f.0 == r.0 && f.1 > 0).map(|f| f.1 -= 1).is_some()) {
                        let _ = write!(c, "HTTP/1.1 503 Busy\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        return;
                    }
                    let (head, body) = match range {
                        Some((a, b)) => (format!("206 Partial Content\r\nContent-Range: bytes {a}-{b}/{}\r\nETag: \"v1\"", data.len()), &data[a..=b]),
                        None => ("200 OK".into(), &data[..]),
                    };
                    let _ = write!(c, "HTTP/1.1 {head}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nContent-Disposition: attachment; filename=\"..\\dado.bin\"\r\nConnection: close\r\n\r\n", body.len());
                    let cut = body.len() > 1 && drops.try_update(Relaxed, Relaxed, |d| d.checked_sub(1)).is_ok();
                    let _ = c.write_all(&body[..if cut { body.len() / 2 } else { body.len() }]);
                    if cut && hold.load(Relaxed) {
                        std::thread::sleep(Duration::from_secs(30));
                    }
                });
            }
        });
        w
    }
    struct Lab(PathBuf, Arc<Engine>);
    impl Drop for Lab {
        fn drop(&mut self) {
            // the engine may be writing its list right now, which makes the folder again
            for _ in 0..8 {
                lock(&self.1.s).dirty = false;
                let _ = std::fs::remove_dir_all(&self.0);
                std::thread::sleep(Duration::from_millis(25));
            }
        }
    }
    fn lab(name: &str) -> Lab {
        let dir = std::env::temp_dir().join(format!("dh-dl-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let e = Engine::open(dir.join("list.json"), &dir.join("none"), || {});
        e.edit(|s| s.d.settings.download_dir = dir.join("out"));
        Lab(dir, e)
    }
    fn until(e: &Engine, what: St) -> Item {
        for _ in 0..1500 {
            let i = lock(&e.s).d.items.last().unwrap().clone();
            if i.status == what {
                return i;
            }
            assert!(i.status != St::Error, "{:?}", i.error);
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("never {what:?}");
    }
    fn bytes(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 7 + i / 251) as u8).collect()
    }
    fn item(w: &Web) -> Item {
        Item { url: format!("http://127.0.0.1:{}/x", w.port), ..Default::default() }
    }

    fn fails(e: &Engine) -> Item {
        for _ in 0..500 {
            let i = lock(&e.s).d.items.last().unwrap().clone();
            if i.status == St::Error {
                return i;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("it did not fail");
    }
    /// A server that answers what the test says: the head after `HTTP/1.1 ` and the body, by the first line of the request.
    fn says(f: impl Fn(&str) -> (String, Vec<u8>) + Send + Sync + 'static) -> String {
        let (l, f) = (TcpListener::bind("127.0.0.1:0").unwrap(), Arc::new(f));
        let at = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || for mut c in l.incoming().flatten() {
            let f = f.clone();
            std::thread::spawn(move || {
                let mut b = vec![0; 8192];
                let n = c.read(&mut b).unwrap_or(0);
                let (head, body) = f(String::from_utf8_lossy(&b[..n]).lines().next().unwrap_or_default());
                _ = write!(c, "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                _ = c.write_all(&body);
            });
        });
        at
    }
    /// A download stopped in the middle.
    fn half(l: &Lab, w: &Web) -> Item {
        l.1.add(Item { limit_kb: 1500, ..item(w) }).unwrap();
        while lock(&l.1.s).d.items.last().unwrap().done() < MB {
            std::thread::sleep(Duration::from_millis(5));
        }
        l.1.pause(None);
        let i = until(&l.1, St::Paused);
        l.1.edit(|s| s.d.items.last_mut().unwrap().limit_kb = 0);
        i
    }

    /// The link expired and opens the login page, or the server takes no parts for a while: what came is not thrown away.
    #[test]
    fn a_half_is_kept_when_the_answer_is_another() {
        let data = bytes(6 << 20);
        let (w, l) = (web(data.clone(), true), lab("kept"));
        let i = half(&l, &w);
        let login = says(|_| ("200 OK\r\nContent-Type: text/html; charset=utf-8".into(), b"<html>sign in</html>".to_vec()));
        let whole = web(data.clone(), false);
        let gone = says(|_| ("200 OK\r\nContent-Type: application/json".into(), br#"{"error":"expired"}"#.to_vec()));
        for (url, words) in [(format!("{login}/x"), "opens a web page"), (item(&whole).url, "no longer accepts"), (format!("{gone}/x"), "no longer accepts")] {
            l.1.relink(i.id, &url).unwrap();
            let bad = fails(&l.1);
            assert!(bad.error.as_ref().unwrap().en.contains(words), "{:?}", bad.error);
            assert_eq!((bad.done(), bad.part().unwrap().metadata().unwrap().len()), (i.done(), data.len() as u64), "{words}");
        }
        let new = web(data.clone(), true);
        l.1.relink(i.id, &item(&new).url).unwrap();
        assert!(std::fs::read(until(&l.1, St::Completed).file.unwrap()).unwrap() == data);
        assert!(lock(&new.asked).iter().filter(|r| r.contains("range: bytes=")).count() > 0);
    }

    /// The disk said no: it is told at once, without asking the server again, and what came is still there.
    #[test]
    fn a_file_that_cannot_be_written_is_told_at_once() {
        use std::os::windows::fs::OpenOptionsExt;
        for n in [39, 112] {
            assert!(matches!(disk(std::io::Error::from_raw_os_error(n)), Stop::Here(e) if e.en.starts_with("The disk is full")));
        }
        let data = bytes(6 << 20);
        let (w, l) = (web(data.clone(), true), lab("disk"));
        let i = half(&l, &w);
        // the paused one lets go of the file a moment later
        let held = (0..200).find_map(|_| std::fs::OpenOptions::new().read(true).share_mode(0).open(i.part().unwrap()).ok().or_else(|| { std::thread::sleep(Duration::from_millis(10)); None })).unwrap();
        let t = Instant::now();
        l.1.resume(Some(i.id));
        let bad = fails(&l.1);
        assert!(bad.error.as_ref().unwrap().en.starts_with("The file could not be written") && t.elapsed() < Duration::from_secs(3), "{:?}", bad.error);
        assert_eq!(bad.done(), i.done());
        drop(held);
        l.1.resume(Some(i.id));
        assert!(std::fs::read(until(&l.1, St::Completed).file.unwrap()).unwrap() == data);
    }

    /// No name from the server: the one at the end of the redirects, or the kind of the file, so that Windows opens it.
    #[test]
    fn a_link_without_a_name_still_gives_one() {
        let at = says(|line| match line.split(' ').nth(1).unwrap_or_default() {
            "/get?id=1" => ("302 Found\r\nLocation: /files/app-1.2.zip?token=x".into(), vec![]),
            "/doc/7" => ("200 OK\r\nContent-Type: application/pdf; x=y".into(), b"%PDF".to_vec()),
            _ => ("200 OK\r\nContent-Type: application/octet-stream".into(), b"PK".to_vec()),
        });
        let l = lab("named");
        for (link, name) in [("/get?id=1", "app-1.2.zip"), ("/doc/7", "7.pdf"), ("/v1.2", "v1.2"), ("/a.bin", "a.bin")] {
            l.1.add(Item { url: format!("{at}{link}"), ..Default::default() }).unwrap();
            let i = until(&l.1, St::Completed);
            assert_eq!((i.name.as_str(), i.file.unwrap().file_name().unwrap().to_str().unwrap()), (name, name));
        }
    }

    /// A server that takes parts and has no tag for the file, only its date: another date is another file.
    #[test]
    fn the_date_says_that_the_file_is_another() {
        let p = |date: &'static str| probe(&says(move |_| (format!("206 Partial Content\r\nContent-Range: bytes 0-0/9\r\nLast-Modified: {date}"), b"x".to_vec())), "").unwrap_or_else(|_| panic!("it answers"));
        let (a, b) = (p("Tue, 01 Dec 2026 00:00:00 GMT"), p("Wed, 02 Dec 2026 00:00:00 GMT"));
        assert!(a.resumable && a.size == 9 && a.etag.contains("01 Dec") && a.etag != b.etag);
        // one made for each answer has the time of the answer: it says nothing about the file
        let now = "Wed, 02 Dec 2026 00:00:30 GMT\r\nDate: Wed, 02 Dec 2026 00:00:31 GMT";
        assert_eq!([p(now).etag, p("yesterday").etag], ["", ""]);
    }

    /// The address where the link ends lasts less than the download: the link itself gives another one.
    #[test]
    fn an_address_that_ends_in_the_middle_is_asked_again() {
        let data = Arc::new(bytes(3 << 20));
        let (n, body) = (AtomicU64::new(0), data.clone());
        // each address answers twice: the look at the file and one piece
        let used: Mutex<HashMap<String, u32>> = Mutex::default();
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || for mut c in l.incoming().flatten() {
            let mut b = vec![0; 8192];
            let k = c.read(&mut b).unwrap_or(0);
            let req = String::from_utf8_lossy(&b[..k]).to_lowercase();
            let path = req.split(' ').nth(1).unwrap_or_default().to_string();
            if path == "/file.bin" {
                _ = write!(c, "HTTP/1.1 302 Found\r\nLocation: /signed/{}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", n.fetch_add(1, Relaxed));
                continue;
            }
            let mut u = lock(&used);
            let times = u.entry(path).or_default();
            *times += 1;
            if *times > 2 {
                _ = write!(c, "HTTP/1.1 403 Expired\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                continue;
            }
            let (x, y) = req.lines().find_map(|l| l.strip_prefix("range: bytes=")).and_then(|r| r.trim().split_once('-')).map(|(a, b)| (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap())).unwrap();
            _ = write!(c, "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {x}-{y}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len(), y - x + 1);
            _ = c.write_all(&body[x..=y]);
        });
        let l = lab("signed");
        l.1.edit(|s| s.d.settings.retries = 1);
        l.1.add(Item { url: format!("{at}/file.bin"), connections: 1, ..Default::default() }).unwrap();
        assert!(std::fs::read(until(&l.1, St::Completed).file.unwrap()).unwrap() == *data);
    }

    /// A server that changes the file in the middle and does not look at `If-Range`: two versions are never joined.
    #[test]
    fn two_versions_are_not_joined() {
        for new in ["bytes X/6291456\r\nETag: W/\"b\"", "bytes X/6291457\r\nETag: W/\"a\""] {
            let first = AtomicBool::new(true);
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let at = format!("http://{}", l.local_addr().unwrap());
            std::thread::spawn(move || for mut c in l.incoming().flatten() {
                let mut b = vec![0; 8192];
                let k = c.read(&mut b).unwrap_or(0);
                let range = String::from_utf8_lossy(&b[..k]).to_lowercase().lines().find_map(|l| Some(l.strip_prefix("range: bytes=")?.trim().to_string())).unwrap();
                let (x, y) = range.split_once('-').map(|(a, b)| (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap())).unwrap();
                let head = if first.swap(false, Relaxed) { "bytes X/6291456\r\nETag: W/\"a\"" } else { new };
                _ = write!(c, "HTTP/1.1 206 Partial Content\r\nContent-Range: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", head.replace('X', &range), y - x + 1);
                _ = c.write_all(&vec![1; y - x + 1]);
            });
            let l = lab("versions");
            l.1.edit(|s| s.d.settings.retries = 0);
            l.1.add(Item { url: format!("{at}/a.bin"), ..Default::default() }).unwrap();
            let bad = fails(&l.1);
            assert!(bad.error.unwrap().en.contains("the file changed") && bad.pieces.iter().all(|p| p.done == 0), "{new}");
        }
    }

    /// The disk where the half is was unplugged: it is asked for, and the download does not start again somewhere else.
    #[test]
    fn a_half_on_a_disk_that_is_away_is_not_forgotten() {
        let Some(root) = ('D'..='Z').map(|c| format!("{c}:\\")).find(|r| !Path::new(r).exists()) else { return };
        let (w, l) = (web(bytes(3 << 20), true), lab("away"));
        let file = Path::new(&root).join("x").join("dado.bin");
        let it = Item { id: 1, status: St::Queued, size: 3 << 20, resumable: true, etag: "\"v1\"".into(), name: "dado.bin".into(), file: Some(file.clone()), pieces: vec![Piece { start: 0, end: 3 << 20, done: MB }], ..item(&w) };
        l.1.edit(|s| s.d.items.push(it));
        let bad = fails(&l.1);
        assert!(bad.error.as_ref().unwrap().en.contains("is not connected"), "{:?}", bad.error);
        assert!(bad.file == Some(file) && bad.done() == MB && !l.0.join("out").exists());
    }

    /// The name was taken meanwhile and an antivirus holds the file: the next try finds what came, and downloads nothing.
    #[test]
    fn a_name_that_cannot_be_given_keeps_the_file() {
        use std::os::windows::fs::OpenOptionsExt;
        let data = bytes(2 << 20);
        let (w, l) = (web(data.clone(), true), lab("name"));
        l.1.add(item(&w)).unwrap();
        let f = until(&l.1, St::Completed).file.unwrap();
        let part = f.with_added_extension("dhpart");
        std::fs::copy(&f, &part).unwrap(); // and `f` is now the file of someone else
        let held = std::fs::OpenOptions::new().read(true).share_mode(3).open(&part).unwrap(); // read and write, not rename
        l.1.edit(|s| {
            let i = &mut s.d.items[0];
            (i.status, i.got, i.pieces) = (St::Queued, 0, vec![Piece { start: 0, end: data.len() as u64, done: data.len() as u64 }]);
        });
        assert_eq!(fails(&l.1).part(), Some(part.clone()));
        drop(held);
        lock(&w.asked).clear();
        l.1.resume(Some(1));
        let i = until(&l.1, St::Completed);
        assert!(i.name == "dado (1).bin" && !part.exists() && std::fs::read(i.file.unwrap()).unwrap() == data);
        assert_eq!(lock(&w.asked).len(), 1, "only the look at the file");
    }

    /// Outside the hours it waits in the queue, where it can be paused, and a paused one does not start with them.
    #[test]
    fn what_waits_for_the_hours_can_be_paused() {
        let (w, l) = (web(bytes(6 << 20), true), lab("hours"));
        for _ in 0..2 {
            l.1.add(Item { limit_kb: 300, ..item(&w) }).unwrap();
        }
        let look = || lock(&l.1.s).d.items.iter().map(|i| i.status).collect::<Vec<_>>();
        let wait = |s: &[St]| assert!((0..300).any(|_| look() == s || { std::thread::sleep(Duration::from_millis(10)); false }), "{:?}", look());
        wait(&[St::Downloading; 2]);
        let m = chrono::Timelike::hour(&chrono::Local::now().time());
        l.1.edit(|s| s.d.settings.schedule = Schedule { enabled: true, start: format!("{:02}:00", (m + 10) % 24), stop: format!("{:02}:00", (m + 11) % 24) });
        wait(&[St::Queued; 2]);
        l.1.pause(Some(1));
        l.1.edit(|s| s.d.settings.schedule.enabled = false);
        wait(&[St::Paused, St::Downloading]);
        l.1.pause(None);
    }

    /// Years of downloads: only what is near the screen is drawn, and the end of the list is still at the end.
    #[test]
    fn a_very_long_list_is_light() {
        use egui_kittest::{Harness, kittest::Queryable};
        let l = lab("long");
        let count = 3000u64;
        l.1.edit(|s| s.d.items = (1..=count).map(|id| Item { id, name: format!("arquivo {id} ação 🎮.zip"), status: St::Completed, page: id == 5, size: 1000, file: Some(l.0.join("x")), ..Default::default() }).collect());
        let (t, sensors) = (I18n::new(dh_core::i18n::Lang::Pt), dh_core::sensors::Sensors::start(|| {}));
        let mut first = true;
        let mut h = Harness::builder().with_size([960.0, 600.0]).build_ui_state(
            move |ui, p: &mut Downloads| {
                if std::mem::take(&mut first) {
                    egui_extras::install_image_loaders(ui.ctx());
                    theme::install(ui.ctx());
                    return;
                }
                egui::ScrollArea::vertical().show(ui, |ui| dh_core::Page::show(p, ui, &mut Cx { t: &t, sensors: &sensors, go: &mut None }));
            },
            Downloads { e: Some(l.1.clone()), ..Default::default() },
        );
        h.run_steps(8);
        let drawn = |h: &Harness<_>| h.query_all_by_label_contains("Mais ações: arquivo").count();
        assert!((1..40).contains(&drawn(&h)), "{}", drawn(&h));
        h.get_by_label("Mais ações: arquivo 3000 ação 🎮.zip");
        let (at, n) = (Instant::now(), 10);
        h.run_steps(n);
        println!("{:?} for each picture, {} lines drawn", at.elapsed() / n as u32, drawn(&h));
        h.hover_at(pos2(400.0, 400.0));
        h.event(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -1e7), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: egui::Modifiers::NONE });
        h.run_steps(60);
        let end = h.get_by_label("Mais ações: arquivo 1 ação 🎮.zip").rect();
        assert!(end.bottom() <= 600.0 && end.top() > 300.0, "{end:?}");
        assert!(drawn(&h) < 40);
    }

    /// A server that is busy for a moment, and that takes fewer connections than were opened: with a single try after the first,
    /// what comes on the other one keeps the refused one waiting instead of ending everything.
    #[test]
    fn a_refused_connection_does_not_stop_the_others() {
        let data = bytes(4 << 20);
        let (w, l) = (web(data.clone(), true), lab("busy"));
        *lock(&w.full) = vec![(0, 1), (plan(data.len() as u64, 2)[1].start as usize, 3)];
        l.1.edit(|s| s.d.settings.retries = 1);
        l.1.add(Item { connections: 2, limit_kb: 700, ..item(&w) }).unwrap();
        let i = until(&l.1, St::Completed);
        assert!(lock(&w.full).iter().all(|f| f.1 == 0), "it was refused as many times as planned");
        assert!(std::fs::read(i.file.unwrap()).unwrap() == data);
    }

    /// It says how long to wait: asking again before that only gets another refusal, and at some places a longer ban.
    #[test]
    fn a_busy_server_says_how_long_to_wait() {
        let (l, first) = (lab("later"), Mutex::new(None::<Instant>));
        let at = says(move |_| {
            let mut f = lock(&first);
            match *f {
                Some(t) if t.elapsed() >= Duration::from_secs(3) => ("200 OK\r\nContent-Type: application/octet-stream".into(), b"done".to_vec()),
                Some(_) => ("410 Gone".into(), vec![]), // it came back too soon
                None => {
                    *f = Some(Instant::now());
                    ("429 Too Many Requests\r\nRetry-After: 3".into(), vec![])
                }
            }
        });
        l.1.add(Item { url: format!("{at}/a.bin"), ..Default::default() }).unwrap();
        assert_eq!(std::fs::read(until(&l.1, St::Completed).file.unwrap()).unwrap(), b"done");
        assert!(near("http://nas:5000/a.b") && !near("https://github.com/a") && !near("http://192.168.0.9/") && !near("http://[::1]/"));
        let h = |v: &str| later(&ureq::http::HeaderMap::from_iter([(ureq::http::header::RETRY_AFTER, v.parse().unwrap())]));
        assert_eq!((h("30"), h("86400"), h("Wed, 21 Oct 2026 07:28:00 GMT"), later(&Default::default())), (30, 600, 0, 0));
    }
    /// What Windows says of a bad certificate becomes words, and nothing is downloaded from there.
    #[test]
    fn a_bad_certificate_in_plain_words() {
        for code in [0x8009_0322u32, 0x8009_0325, 0x8009_0328, 0x800B_0101, 0x800B_0109] {
            let s = secure(&format!("something in the language of Windows (os error {})", code as i32));
            assert!(s.en.starts_with("The certificate of the server is not valid") && s.pt.starts_with("O certificado"), "{code:x}: {}", s.en);
        }
        assert_eq!(secure("no common algorithm (os error -2146893007)").en, "The secure connection did not open: no common algorithm");
        assert_eq!(net(ureq::Error::Io(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "Peer disconnected"))).en, "The server closed the connection in the middle.");
        assert!(net(ureq::Error::ConnectProxyFailed("HTTP/1.1 407".into())).en.contains("proxy of Windows") && net(ureq::Error::StatusCode(429)).en.contains("asked to wait"));
    }
    /// Real servers made for this, one small request to each.
    #[test]
    #[ignore = "needs the internet"]
    fn bad_certificates_of_the_internet() {
        for s in ["expired", "wrong.host", "self-signed", "untrusted-root"] {
            let Err(Stop::Failed(e) | Stop::Offline(e) | Stop::Busy(e, _)) = probe(&format!("https://{s}.badssl.com/"), "") else { panic!("{s} was accepted") };
            // this site is slow at times: a connection that never opened proves nothing
            assert!(e.en.starts_with("The certificate of the server is not valid") || e.en.contains("too long to answer"), "{s}: {}", e.en);
            println!("{s}: {}", e.en);
        }
    }

    /// The link expired in the middle: with a new one only what is missing is asked, and another file starts over.
    #[test]
    fn a_new_link_goes_on_from_where_it_stopped() {
        let data = bytes(6 << 20);
        let (w, l) = (web(data.clone(), true), lab("relink"));
        let half = |n: usize| {
            l.1.add(Item { limit_kb: 1500, ..item(&w) }).unwrap();
            while lock(&l.1.s).d.items[n].done() < MB {
                std::thread::sleep(Duration::from_millis(5));
            }
            l.1.pause(None);
            until(&l.1, St::Paused)
        };
        let i = half(0);
        let new = web(data.clone(), true);
        assert!(l.1.relink(i.id, "file:///c:/x").is_err());
        l.1.edit(|s| s.d.items[0].limit_kb = 0);
        l.1.relink(i.id, &format!(" http://127.0.0.1:{}/novo.bin ", new.port)).unwrap();
        let i2 = until(&l.1, St::Completed);
        assert_eq!((i2.name, i2.file.clone()), (i.name, i.file));
        assert!(std::fs::read(i2.file.unwrap()).unwrap() == data);
        let asked: u64 = lock(&new.asked).iter().filter_map(|r| r.lines().find_map(|l| l.strip_prefix("range: bytes=")).and_then(|r| r.trim().split_once('-').map(|(a, b)| b.parse::<u64>().unwrap() - a.parse::<u64>().unwrap() + 1))).sum();
        assert!(asked < data.len() as u64 - MB / 2, "{asked}");

        let i = half(1);
        let other = bytes(5 << 20);
        let new = web(other.clone(), true);
        l.1.edit(|s| s.d.items[1].limit_kb = 0);
        l.1.relink(i.id, &format!("http://127.0.0.1:{}/x", new.port)).unwrap();
        assert!(std::fs::read(until(&l.1, St::Completed).file.unwrap()).unwrap() == other);
    }

    #[test]
    fn a_silent_connection_is_left_and_asked_again() {
        let data = bytes(300_000);
        let (w, l) = (web(data.clone(), false), lab("silent"));
        w.hold.store(true, Relaxed);
        w.drops.store(2, Relaxed); // the question about the file and the first try
        l.1.edit(|s| s.d.items.push(item(&w)));
        let t = Instant::now();
        let i = until(&l.1, St::Completed);
        assert!(t.elapsed() < Duration::from_secs(14), "it waited for the server");
        assert_eq!(std::fs::read(i.file.unwrap()).unwrap(), data);
    }

    #[test]
    fn pieces_resume_and_checksum() {
        let data = bytes(6 << 20);
        let w = web(data.clone(), true);
        let l = lab("pieces");
        w.drops.store(2, Relaxed); // two connections fall: they go on from there
        let sha: String = sha2::Digest::finalize({ let mut h = <sha2::Sha256 as sha2::Digest>::new(); sha2::Digest::update(&mut h, &data); h }).iter().map(|b| format!("{b:02x}")).collect();
        l.1.add(Item { sha256: sha.clone(), ..item(&w) }).unwrap();
        let i = until(&l.1, St::Completed);
        let f = i.file.unwrap();
        assert_eq!((i.name.as_str(), f.parent().unwrap()), ("dado.bin", l.0.join("out").as_path()));
        assert!(std::fs::read(&f).unwrap() == data);
        assert!(!f.with_added_extension("dhpart").exists());
        assert!(std::fs::read_to_string(format!("{}:Zone.Identifier", f.display())).unwrap().contains("ZoneId=3"));
        assert!(lock(&w.asked).iter().filter(|r| r.contains("if-range: \"v1\"")).count() >= 12);

        // paused in the middle, closed, opened again: only what is missing is asked
        l.1.add(Item { limit_kb: 1500, ..item(&w) }).unwrap();
        while lock(&l.1.s).d.items[1].done() < MB {
            std::thread::sleep(Duration::from_millis(5));
        }
        l.1.pause(None);
        let half = until(&l.1, St::Paused);
        assert!(half.done() < data.len() as u64);
        std::thread::sleep(Duration::from_millis(300)); // the list is written right after
        let again = Engine::open(l.0.join("list.json"), &l.0.join("none"), || {});
        assert_eq!(lock(&again.s).d.items[1].done(), half.done());
        lock(&w.asked).clear();
        again.edit(|s| s.d.items[1].limit_kb = 0);
        again.resume(Some(2));
        let i = until(&again, St::Completed);
        assert_eq!(i.name, "dado (1).bin");
        assert!(std::fs::read(i.file.unwrap()).unwrap() == data);
        let asked: u64 = lock(&w.asked).iter().filter_map(|r| r.lines().find_map(|l| l.strip_prefix("range: bytes=")).and_then(|r| r.trim().split_once('-').map(|(a, b)| b.parse::<u64>().unwrap() - a.parse::<u64>().unwrap() + 1))).sum();
        assert!(asked <= data.len() as u64 - half.done() + 1, "{asked}");

        // a wrong sum leaves nothing behind
        l.1.add(Item { sha256: "0".repeat(64), ..item(&w) }).unwrap();
        for _ in 0..1000 {
            if lock(&l.1.s).d.items[2].status == St::Error {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let i = lock(&l.1.s).d.items[2].clone();
        assert!(i.error.unwrap().en.contains("SHA-256"));
        assert_eq!(std::fs::read_dir(l.0.join("out")).unwrap().count(), 2);
        assert!(l.1.add(Item { sha256: "abc".into(), ..item(&w) }).is_err(), "a mistyped sum is refused, not ignored");
    }

    /// A list that another program holds is not an empty list.
    #[test]
    fn a_list_that_cannot_be_read_is_not_replaced() {
        use std::os::windows::fs::OpenOptionsExt;
        let l = lab("held");
        let f = l.0.join("held.json");
        let was = br#"{"items":[{"id":7,"url":"https://x.invalid/a","status":"paused"}],"imported":true}"#;
        std::fs::write(&f, was).unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&f).unwrap();
        let e = Engine::open(f.clone(), &l.0.join("none"), || {});
        drop(held);
        e.edit(|s| s.d.settings.retries = 3);
        std::thread::sleep(Duration::from_millis(300));
        assert!(lock(&e.s).save_error.is_some() && std::fs::read(&f).unwrap() == was);
        assert_eq!(lock(&Engine::open(f, &l.0.join("none"), || {}).s).d.items.len(), 1);
    }
    /// Paused while the finished file was being checked: it goes on from there, and nothing is asked again.
    #[test]
    fn paused_at_the_end_does_not_start_again() {
        let data = bytes(2 << 20);
        let w = web(data.clone(), true);
        let l = lab("end");
        l.1.add(item(&w)).unwrap();
        let f = until(&l.1, St::Completed).file.unwrap();
        let part = f.with_added_extension("dhpart");
        std::fs::rename(&f, &part).unwrap();
        lock(&w.asked).clear();
        l.1.edit(|s| {
            let i = &mut s.d.items[0];
            (i.status, i.got, i.pieces) = (St::Queued, 0, vec![Piece { start: 0, end: data.len() as u64, done: data.len() as u64 }]);
        });
        let i = until(&l.1, St::Completed);
        assert!(i.file.as_ref() == Some(&f) && std::fs::read(&f).unwrap() == data && !part.exists());
        assert_eq!(lock(&w.asked).len(), 1, "only the look at the file");
        // told to stop before the file has its name: it keeps the half name, and the list says where
        std::fs::rename(&f, &part).unwrap();
        lock(&l.1.s).d.items[0].pieces = vec![Piece { start: 0, end: data.len() as u64, done: data.len() as u64 }];
        lock(&l.1.s).d.items[0].status = St::Paused;
        assert!(matches!(l.1.run(1, &AtomicBool::new(true)), Err(Stop::Asked)) && part.exists() && !f.exists());
    }

    #[test]
    fn server_without_ranges() {
        let data = bytes(300_000);
        let w = web(data.clone(), false);
        let l = lab("plain");
        w.drops.store(1, Relaxed); // half a file is not a finished file
        l.1.add(Item { name: "nome.txt".into(), ..item(&w) }).unwrap();
        // the first answer is to the probe, which is cut, and does not matter
        let i = until(&l.1, St::Completed);
        assert!(!i.resumable && i.name == "nome.txt");
        assert!(std::fs::read(i.file.unwrap()).unwrap() == data);
        w.drops.store(2, Relaxed);
        l.1.add(item(&w)).unwrap();
        assert!(std::fs::read(until(&l.1, St::Completed).file.unwrap()).unwrap() == data);
        // cancelling a finished one keeps the file
        let f = lock(&l.1.s).d.items[1].file.clone().unwrap();
        l.1.cancel(2, true);
        assert!(f.exists() && lock(&l.1.s).d.items.len() == 1);
    }

    #[test]
    fn what_began_waits_for_the_network() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let l = lab("offline");
        let url = format!("http://127.0.0.1:{port}/x");
        l.1.edit(|s| {
            s.d.settings.retries = 1;
            s.d.items.push(Item { id: 1, url: url.clone(), size: 9, ..Default::default() });
            s.d.items.push(Item { id: 2, url, ..Default::default() });
        });
        let look = |n: usize| lock(&l.1.s).d.items[n].clone();
        for _ in 0..2000 {
            if look(1).status == St::Error {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(look(1).status, St::Error, "a link that never worked gives up");
        assert!(look(0).status == St::Downloading && look(0).error.is_some());
        let data = bytes(700_000);
        let _w = serve(TcpListener::bind(("127.0.0.1", port)).unwrap(), data.clone(), true, "application/octet-stream");
        l.1.cancel(2, true);
        assert!(std::fs::read(until(&l.1, St::Completed).file.unwrap()).unwrap() == data);
    }
    #[test]
    fn a_page_is_not_the_file() {
        let w = serve(TcpListener::bind("127.0.0.1:0").unwrap(), b"<html>login</html>".to_vec(), false, "text/html; charset=utf-8");
        let l = lab("page");
        l.1.add(Item { name: "jogo.zip".into(), ..item(&w) }).unwrap();
        assert!(until(&l.1, St::Completed).page);
        l.1.add(Item { name: "site.HTML".into(), ..item(&w) }).unwrap();
        assert!(!until(&l.1, St::Completed).page);
    }
    #[test]
    fn what_closing_stopped_goes_on() {
        let l = lab("again");
        let f = l.0.join("old.json");
        let it = |id, status, by_schedule| Item { id, status, by_schedule, url: "http://127.0.0.1:9/".into(), ..Default::default() };
        let mut d = Saved { imported: true, items: vec![it(1, St::Downloading, false), it(2, St::Paused, true), it(3, St::Paused, false)], ..Default::default() };
        // hours that are never now: nothing starts, and they stay in the queue
        let m = chrono::Timelike::hour(&chrono::Local::now().time());
        d.settings.schedule = Schedule { enabled: true, start: format!("{:02}:00", (m + 10) % 24), stop: format!("{:02}:00", (m + 11) % 24) };
        std::fs::write(&f, serde_json::to_vec(&d).unwrap()).unwrap();
        let e = Engine::open(f, &l.0.join("none"), || {});
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(lock(&e.s).d.items.iter().map(|i| i.status).collect::<Vec<_>>(), [St::Queued, St::Queued, St::Paused]);
    }
    #[test]
    fn electron_list() {
        let dir = std::env::temp_dir().join(format!("dh-dl-{}-old", std::process::id()));
        std::fs::create_dir_all(dir.join("downloads")).unwrap();
        std::fs::write(dir.join("downloads/settings.json"), r#"{"downloadDir":"D:\\X","maxConcurrent":99,"globalSpeedLimitKBps":7,"schedule":{"enabled":true,"start":"02:00","stop":"03:00"}}"#).unwrap();
        std::fs::write(dir.join("downloads/queue.json"), r#"[{"id":"a","url":"https://x/y.zip","fileName":"y.zip","status":"completed","filePath":"D:\\X\\y.zip","size":5},{"id":"b","url":"https://x/z","fileName":"z","status":"downloading","partPath":"D:\\X\\z.dhpart","pieces":[{"start":0,"end":9,"done":3}]},{"url":"file:///c"}]"#).unwrap();
        let mut d = Saved::default();
        import(&mut d, &dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(d.settings.max_concurrent == 10 && d.settings.limit_kb == 7 && d.settings.schedule.start == "02:00" && d.settings.retries == 5);
        assert_eq!(d.items.len(), 2);
        assert_eq!((d.items[0].status, d.items[1].status), (St::Completed, St::Paused));
        assert!(d.items[1].file.is_none() && d.items[1].pieces.is_empty());
    }
    #[test]
    #[ignore = "uses the internet and drops the network: only in the test VM"]
    fn vm_a_real_download_survives_a_dead_network() {
        dh_core::sys::only_in_vm();
        let l = lab("real");
        l.1.add(Item { url: "https://www.python.org/ftp/python/3.13.0/python-3.13.0-embed-amd64.zip".into(), limit_kb: 700, connections: 4, ..Default::default() }).unwrap();
        let look = || { let s = lock(&l.1.s); let i = &s.d.items[0]; (i.status, i.done() / 1024, i.pieces.len(), (i.speed / 1024.0) as u64, i.error.clone()) };
        std::thread::sleep(Duration::from_secs(5));
        println!("limited to 700 KB/s: {:?}", look());
        dh_core::proc::ps("Get-NetAdapter -Physical | Disable-NetAdapter -Confirm:$false; Start-Sleep 5; Get-NetAdapter -Physical | Enable-NetAdapter -Confirm:$false", Duration::from_secs(240)).unwrap();
        println!("network back: {:?}", look());
        for _ in 0..90 {
            std::thread::sleep(Duration::from_secs(1));
            if !matches!(look().0, St::Downloading) { break }
        }
        println!("{:?}", look());
        let f = lock(&l.1.s).d.items[0].file.clone().unwrap();
        assert_eq!(look().0, St::Completed);
        let list = dh_core::proc::ps(&format!("Add-Type -A System.IO.Compression.FileSystem; ([IO.Compression.ZipFile]::OpenRead('{}').Entries | % {{ $s = $_.Open(); $s.CopyTo([IO.Stream]::Null); $_.Name }}).Count", f.display()), Duration::from_secs(60)).unwrap();
        println!("the zip opens: {} files", list.trim());
        for (url, what) in [("https://www.python.org/nao-existe.zip", "404"), ("https://nao-existe.invalid/a", "name")] {
            l.1.edit(|s| s.d.settings.retries = 0);
            l.1.add(Item { url: url.into(), ..Default::default() }).unwrap();
            std::thread::sleep(Duration::from_secs(8));
            println!("{what}: {:?}", lock(&l.1.s).d.items.last().unwrap().error);
        }
    }
}
