//! Downloads in pieces over several connections: queue, resume, speed limits, hours and SHA-256.
use crate::{Say, lock, say};
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, i18n::I18n, settings, sys, web};
use eframe::egui::{self, DragValue, RichText, TextEdit, Ui, vec2};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Read;
use std::os::windows::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const MB: u64 = 1 << 20;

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
        let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
        Self { download_dir: home.join(r"Downloads\DarkHub"), max_concurrent: 3, default_connections: 0, max_connections: 32, limit_kb: 0, retries: 5, organize_by_category: false, schedule: Schedule::default() }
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
    save_error: Option<Say>,
}

/// Bytes per second. `take` says how long to wait.
#[derive(Default)]
struct Throttle(Mutex<Option<Instant>>);
impl Throttle {
    fn take(&self, n: usize, rate: u64) -> Duration {
        if rate == 0 {
            return Duration::ZERO;
        }
        let now = Instant::now();
        let mut free = lock(&self.0);
        let start = free.unwrap_or(now).max(now);
        *free = Some(start + Duration::from_secs_f64(n as f64 / rate as f64));
        start - now
    }
}

struct Engine {
    s: Mutex<State>,
    bell: Condvar,
    file: PathBuf,
    all: Throttle,
    wake: Box<dyn Fn() + Send + Sync>,
}

enum Stop {
    /// The user, or the hours.
    Asked,
    /// No network, or the server is out of reach: worth waiting for.
    Offline(Say),
    Failed(Say),
}
impl<T: Into<Say>> From<T> for Stop {
    fn from(e: T) -> Self {
        Stop::Failed(e.into())
    }
}

fn agent(secure: bool, body: Option<Duration>) -> ureq::Agent {
    use ureq::config::AutoHeaderValue;
    let tls = ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    let c = ureq::Agent::config_builder()
        .https_only(secure) // an https link never ends in plain http
        .max_redirects(8)
        .http_status_as_error(false)
        .timeout_resolve(Some(Duration::from_secs(20)))
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(body)
        .accept_encoding(AutoHeaderValue::Provided(Arc::new("identity".into())))
        .user_agent("DarkHub")
        .tls_config(tls);
    c.build().into()
}

pub(crate) fn net(e: ureq::Error) -> Say {
    match e {
        ureq::Error::RequireHttpsOnly(_) => say!("O servidor tentou redirecionar de HTTPS para HTTP inseguro. Download bloqueado.", "The server tried to redirect from HTTPS to insecure HTTP. Download blocked."),
        ureq::Error::TooManyRedirects => say!("Redirecionamentos demais.", "Too many redirects."),
        ureq::Error::Timeout(_) => say!("O servidor demorou demais para responder.", "The server took too long to answer."),
        ureq::Error::HostNotFound => say!("Endereço não encontrado.", "Address not found."),
        // Windows' own name errors: no such name, or no DNS server answering
        ureq::Error::Io(e) if matches!(e.raw_os_error(), Some(11001..=11004)) => say!("Endereço não encontrado. Confira o link e a sua internet.", "Address not found. Check the link and your internet."),
        ureq::Error::Io(e) => say!("A conexão falhou: {}", "The connection failed: {}", e),
        e => e.to_string().into(),
    }
}
fn lost(e: ureq::Error) -> Stop {
    use ureq::Error::{ConnectionFailed, HostNotFound, Io, Timeout};
    let off = matches!(e, Timeout(_) | HostNotFound | Io(_) | ConnectionFailed);
    if off { Stop::Offline(net(e)) } else { Stop::Failed(net(e)) }
}
fn http(code: u16) -> Say {
    match code {
        401 | 403 => say!("O servidor recusou o acesso (HTTP {}).", "The server refused access (HTTP {}).", code),
        404 | 410 => say!("O arquivo não existe mais nesse endereço (HTTP {}).", "The file is no longer at that address (HTTP {}).", code),
        _ => say!("O servidor respondeu HTTP {}.", "The server answered HTTP {}.", code),
    }
}

struct Probe {
    size: u64,
    resumable: bool,
    etag: String,
    name: Option<String>,
    url: String,
    html: bool,
}

fn get(url: &str, referer: &str, range: Option<(u64, u64)>, etag: &str) -> Result<ureq::http::Response<ureq::Body>, Stop> {
    // A piece that stalls is asked again from where it was; the limit is not a failure while bytes arrive.
    // shortcut: a stalled download that cannot be resumed waits for the connection to drop, needs a socket idle limit
    let mut r = agent(url.starts_with("https:"), range.map(|_| Duration::from_secs(120))).get(url);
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
        c => return Err(http(c).into()),
    };
    let html = h("content-type").is_some_and(|c| c.trim().to_lowercase().starts_with("text/html"));
    Ok(Probe { size, resumable, etag: h("etag").unwrap_or_default(), name: h("content-disposition").and_then(|d| disposition(&d)), url: r.get_uri().to_string(), html })
}

impl Engine {
    fn open(file: PathBuf, electron: &Path, wake: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        let raw = std::fs::read(&file);
        let mut d = match &raw {
            Ok(b) => serde_json::from_slice::<Saved>(b).unwrap_or_else(|_| {
                let _ = std::fs::rename(&file, file.with_extension("damaged.json")); // kept, for the owner to look at
                Saved { imported: true, ..Default::default() }
            }),
            Err(_) => Saved::default(),
        };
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
        let e = Arc::new(Self { s: Mutex::new(State { d, inside: true, ..Default::default() }), bell: Condvar::new(), file, all: Throttle::default(), wake: Box::new(wake) });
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
                    (i.status, i.by_schedule) = (St::Paused, true);
                } else if inside && std::mem::take(&mut i.by_schedule) && i.status == St::Paused {
                    i.status = St::Queued;
                }
            }
            s.dirty = true;
        }
        while s.inside && s.tasks.len() < s.d.settings.max_concurrent {
            let Some(i) = s.d.items.iter_mut().find(|i| i.status == St::Queued) else { break };
            (i.status, i.error, i.speed) = (St::Downloading, None, 0.0);
            let (id, stop) = (i.id, Arc::new(AtomicBool::new(false)));
            let last = (Instant::now(), i.done());
            let _busy = dh_core::proc::Busy::new("downloads em andamento (voltam para a fila ao abrir o app)", "running downloads (back in the queue when the app opens)");
            s.tasks.insert(id, Task { stop: stop.clone(), last, _busy });
            let me = self.clone();
            std::thread::spawn(move || {
                let r = me.run(id, &stop);
                let mut s = lock(&me.s);
                if stop.load(Relaxed) && !matches!(r, Err(Stop::Failed(_))) || !s.tasks.get(&id).is_some_and(|t| Arc::ptr_eq(&t.stop, &stop)) {
                    return; // whoever stopped it already wrote the state
                }
                s.tasks.remove(&id);
                if let Some(i) = s.d.items.iter_mut().find(|i| i.id == id) {
                    match r {
                        Ok(()) => i.status = St::Completed,
                        Err(Stop::Failed(e) | Stop::Offline(e)) => (i.status, i.error) = (St::Error, Some(e)),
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
        let busy = !s.tasks.is_empty();
        if s.dirty || busy {
            s.dirty = false;
            let json = serde_json::to_vec(&s.d).expect("plain data");
            // the screen and the downloads do not wait for the disk
            drop(s);
            let r = settings::write_atomic(&self.file, &json);
            s = lock(&self.s);
            s.save_error = r.err().map(|e| say!("A lista não pôde ser salva: {}", "The list could not be saved: {}", e));
            if s.dirty {
                return true; // changed meanwhile, and its bell has already rung
            }
        }
        if busy {
            (self.wake)();
        }
        let idle = if busy { 1 } else if sch.enabled { 20 } else { 3600 };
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
        let last = url.path_segments().and_then(|mut p| p.next_back()).unwrap_or_default();
        let name = clean_name(if locked { &new.name } else { last });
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
        self.edit(|s| s.d.items.iter_mut().filter(|i| if let Some(x) = id { x == i.id && i.status != St::Completed && i.status != St::Downloading } else { matches!(i.status, St::Paused | St::Error) }).for_each(|i| (i.status, i.by_schedule) = (St::Queued, false)));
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
                if let Some(p) = i.part() {
                    let _ = std::fs::remove_file(p); // may not exist yet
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
            let (count, max, e) = match e {
                Stop::Asked => return Err(Stop::Asked),
                Stop::Failed(e) => (&mut n.0, tries, e),
                Stop::Offline(e) => (&mut n.1, if began && tries > 1 { 1000 } else { tries }, e),
            };
            *count += 1;
            if *count >= max {
                return Err(e.into());
            }
            if now <= before {
                self.with(id, stop, |i| i.error = Some(e))?;
            }
            let end = Instant::now() + Duration::from_secs((1 << (*count - 1).min(4)).min(15));
            while Instant::now() < end && !stop.load(Relaxed) && !halt.load(Relaxed) {
                std::thread::sleep(Duration::from_millis(100));
            }
            Ok(())
        };
        let mut attempt = (0, 0);
        let p = loop {
            match probe(&it.url, &it.referer) {
                Ok(p) => break p,
                Err(e @ Stop::Offline(_)) => again(&mut attempt, it.size > 0 || it.done() > 0, 0, 0, e)?,
                Err(e) => return Err(e),
            }
            self.with(id, stop, |_| ())?;
        };
        let part_there = it.part().is_some_and(|p| p.is_file());
        // a file that changed there, or lost its half here, starts again
        let fresh = !p.resumable || !part_there || it.pieces.is_empty() || it.size != p.size || (!it.etag.is_empty() && it.etag != p.etag);
        let file = match it.file.clone().filter(|_| !fresh) {
            Some(f) => f,
            None => {
                if let Some(old) = it.part().filter(|_| part_there) {
                    std::fs::remove_file(old)?;
                }
                let name = p.name.as_deref().filter(|_| !it.locked).map(clean_name).unwrap_or(it.name.clone());
                let dir = if set.organize_by_category { set.download_dir.join(category(&name)) } else { set.download_dir.clone() };
                std::fs::create_dir_all(&dir).map_err(|e| say!("Não foi possível criar {}: {}", "Could not create {}: {}", dir.display(), e))?;
                self.reserve(id, stop, &dir, &name)?
            }
        };
        if let Some(free) = free_space(file.parent().expect("has a folder"))
            && free < p.size.saturating_sub(if fresh { 0 } else { it.done() })
        {
            return Err(say!("Espaço em disco insuficiente.", "Not enough disk space.").into());
        }
        let part = file.with_added_extension("dhpart");
        let f = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(&part)?;
        let pieces = self.with(id, stop, |i| {
            if fresh {
                let n = if it.connections > 0 { it.connections } else { auto(p.size) }.min(set.max_connections);
                (i.pieces, i.got) = (if p.resumable { plan(p.size, n) } else { vec![] }, 0);
            }
            (i.size, i.resumable, i.etag) = (p.size, p.resumable, p.etag.clone());
            i.page = p.html && !i.name.rsplit_once('.').is_some_and(|x| ["html", "htm", "xhtml", "mht", "mhtml"].contains(&x.1.to_lowercase().as_str()));
            i.error = None;
            i.pieces.clone()
        })?;
        let (one, limit) = (Throttle::default(), it.limit_kb * 1024);
        let wait = |n: usize| {
            let all = lock(&self.s).d.settings.limit_kb * 1024;
            let mut left = one.take(n, limit).max(self.all.take(n, all));
            while !left.is_zero() && !stop.load(Relaxed) {
                let nap = left.min(Duration::from_millis(200));
                std::thread::sleep(nap);
                left -= nap;
            }
        };
        if p.resumable {
            f.set_len(p.size)?;
            let next = AtomicU64::new(0);
            let todo: Vec<usize> = (0..pieces.len()).filter(|i| pieces[*i].done < pieces[*i].end - pieces[*i].start).collect();
            let n = (if it.connections > 0 { it.connections } else { auto(p.size) }).min(set.max_connections).min(todo.len());
            std::thread::scope(|sc| {
                let all: Vec<_> = (0..n)
                    .map(|_| {
                        sc.spawn(|| -> Result<(), Stop> {
                            while let Some(&k) = todo.get(next.fetch_add(1, Relaxed) as usize) {
                                let mut attempt = (0, 0);
                                loop {
                                    if halt.load(Relaxed) {
                                        return Ok(());
                                    }
                                    let Piece { start, end, done } = self.with(id, stop, |i| i.pieces[k].clone())?;
                                    let mut at = start + done;
                                    let r = self.piece(&p, &it.referer, (at, end), &mut |b| {
                                        if halt.load(Relaxed) {
                                            return Err(Stop::Asked);
                                        }
                                        f.seek_write(b, at)?;
                                        at += b.len() as u64;
                                        self.with(id, stop, |i| (i.pieces[k].done, i.error) = (at - start, None))?;
                                        wait(b.len());
                                        Ok(())
                                    });
                                    match r {
                                        Ok(()) => break,
                                        Err(e) => again(&mut attempt, true, start + done, at, e).inspect_err(|_| halt.store(true, Relaxed))?,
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
                        Err(e @ Stop::Failed(_)) => out = Err(e),
                        Err(e) if out.is_ok() => out = Err(e),
                        _ => {}
                    }
                }
                out
            })?;
        } else {
            let mut attempt = (0, 0);
            loop {
                f.set_len(0)?; // the server always starts from the beginning
                self.with(id, stop, |i| i.got = 0)?;
                let mut at = 0u64;
                let r = (|| -> Result<(), Stop> {
                    let mut r = get(&p.url, &it.referer, None, "")?;
                    if r.status() != 200 {
                        return Err(http(r.status().as_u16()).into());
                    }
                    self.read(r.body_mut().as_reader(), &mut |b| {
                        f.seek_write(b, at)?;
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
                match r {
                    Ok(()) => break,
                    // progress is lost each time, so it does not give tries back, nor is it worth hours of new starts
                    Err(Stop::Offline(e)) if at > 0 => again(&mut attempt, true, 0, 0, Stop::Failed(e))?,
                    Err(e) => again(&mut attempt, true, 0, 0, e)?,
                }
            }
        }
        f.sync_all()?;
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
        let mut end = file.clone();
        if end.exists() {
            end = self.reserve(id, stop, file.parent().expect("has a folder"), &file.file_name().expect("has a name").to_string_lossy())?;
        }
        std::fs::rename(&part, &end)?;
        self.with(id, stop, |i| {
            i.name = end.file_name().expect("has a name").to_string_lossy().into();
            (i.file, i.size, i.got) = (Some(end), size, size);
            i.pieces.clear();
        })
    }

    /// Picks a name that nobody uses, on disk or in the list, and keeps it for this item.
    fn reserve(&self, id: u64, stop: &AtomicBool, dir: &Path, name: &str) -> Result<PathBuf, Stop> {
        let mut s = lock(&self.s);
        if stop.load(Relaxed) {
            return Err(Stop::Asked);
        }
        let taken: Vec<PathBuf> = s.d.items.iter().filter(|i| i.id != id).filter_map(|i| i.file.clone()).collect();
        let f = unique(dir, name, |p| p.exists() || p.with_added_extension("dhpart").exists() || taken.iter().any(|t| t == p));
        let i = s.d.items.iter_mut().find(|i| i.id == id).ok_or(Stop::Asked)?;
        i.name = f.file_name().expect("has a name").to_string_lossy().into();
        i.file = Some(f.clone());
        Ok(f)
    }

    fn piece(&self, p: &Probe, referer: &str, (from, to): (u64, u64), sink: &mut dyn FnMut(&[u8]) -> Result<(), Stop>) -> Result<(), Stop> {
        let mut r = get(&p.url, referer, Some((from, to)), &p.etag)?;
        let range = r.headers().get("content-range").and_then(|v| v.to_str().ok()).unwrap_or_default();
        // some servers answer another range than the one asked
        if r.status() != 206 || !range.trim().starts_with(&format!("bytes {from}-")) {
            let c = r.status().as_u16();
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
                Err(e) => return Err(Stop::Offline(say!("A conexão falhou: {}", "The connection failed: {}", e))),
            }
        }
    }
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
    let device = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul") || stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && stem.ends_with(|c: char| c.is_ascii_digit());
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
    }
    s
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

#[derive(Default)]
pub struct Downloads {
    e: Option<Arc<Engine>>,
    load: Job<Arc<Engine>>,
    urls: String,
    new: Item,
    set: Option<Settings>,
    msg: Option<Result<String, String>>,
    /// Waiting for a yes to delete what was half downloaded; `true` also takes it off the list.
    ask: Option<(u64, bool)>,
}

impl Downloads {
    fn open(&mut self, ctx: &egui::Context) {
        let c = ctx.clone();
        self.load.start(ctx, move || Engine::open(settings::data_dir().join("downloads.json"), &settings::electron_dir(), move || c.request_repaint()));
    }

    fn add(&mut self, t: &I18n) {
        let e = self.e.clone().expect("loaded");
        let urls: Vec<String> = self.urls.split_whitespace().map(Into::into).collect();
        let one = urls.len() == 1;
        let mut bad = vec![];
        let n = urls.len();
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
        let ok = n - bad.len();
        if ok > 0 {
            self.new.name.clear();
            self.new.sha256.clear();
        }
        // the ones refused stay in the box to be corrected
        self.urls = bad.iter().map(|b| b.0.as_str()).collect::<Vec<_>>().join("\n");
        self.msg = Some(match bad.first() {
            Some((u, m)) => Err(format!("{}: {u}", m.of(t))),
            None => Ok(t.t("downloads.added").replace("{n}", &ok.to_string())),
        });
    }

    fn settings(&mut self, ui: &mut Ui, t: &I18n) {
        let e = self.e.clone().expect("loaded");
        let Some(set) = &mut self.set else { return };
        let before = set.clone();
        ui::card(ui, |ui| {
            ui::section(ui, t.t("downloads.settings"));
            ui.horizontal(|ui| {
                ui.label(t.t("downloads.saveTo"));
                ui.label(RichText::new(set.download_dir.display().to_string()).font(theme::mono(12.0)).color(P.text));
                if ui::button(ui, t.t("downloads.choose"), true).clicked()
                    && let Some(d) = rfd::FileDialog::new().pick_folder()
                {
                    set.download_dir = d;
                }
            });
            let row = |ui: &mut Ui, k: &str, w: DragValue| {
                ui.horizontal(|ui| {
                    let r = ui.add(w);
                    let l = ui.label(t.t(k));
                    r.labelled_by(l.id);
                });
            };
            row(ui, "downloads.maxConcurrent", DragValue::new(&mut set.max_concurrent).range(1..=10));
            let auto = t.t("downloads.auto").to_string();
            row(ui, "downloads.defaultConnections", DragValue::new(&mut set.default_connections).range(0..=set.max_connections).custom_formatter(move |v, _| if v == 0.0 { auto.clone() } else { v.to_string() }));
            row(ui, "downloads.maxConnections", DragValue::new(&mut set.max_connections).range(1..=64));
            row(ui, "downloads.globalLimit", DragValue::new(&mut set.limit_kb).range(0..=10_000_000));
            row(ui, "downloads.retries", DragValue::new(&mut set.retries).range(0..=20));
            dh_core::ui::check(ui, &mut set.organize_by_category, t.t("downloads.organize"));
            ui.horizontal(|ui| {
                dh_core::ui::check(ui, &mut set.schedule.enabled, t.t("downloads.schedule"));
                for h in [&mut set.schedule.start, &mut set.schedule.stop] {
                    let color = if minutes(h).is_some() { P.text } else { P.bad };
                    ui.add(TextEdit::singleline(h).desired_width(50.0).text_color(color));
                }
                if set.schedule.enabled && (minutes(&set.schedule.start).is_none() || minutes(&set.schedule.stop).is_none()) {
                    ui.label(RichText::new(t.tx("Use horas como 01:00 e 07:00.", "Use hours like 01:00 and 07:00.")).color(P.bad));
                }
            });
        });
        if *set != before {
            let s = set.clone();
            e.edit(|x| x.d.settings = s);
        }
    }

    /// The item to cancel (`true`: and take off the list), when asked.
    fn item(&self, ui: &mut Ui, t: &I18n, e: &Engine, i: &Item) -> Option<(u64, bool)> {
        let mut drop_it = None;
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                let w = ui.available_width() - 330.0;
                ui.allocate_ui(vec2(w, 34.0), |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(w);
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.add(egui::Label::new(RichText::new(&i.name).color(P.strong)).truncate());
                        ui.add(egui::Label::new(RichText::new(&i.url).font(theme::mono(11.0)).color(P.muted)).truncate()).on_hover_text(&i.url);
                    })
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui::button(ui, t.tx("Tirar da lista", "Remove from list"), true).on_hover_text(t.tx("Um arquivo concluído continua na pasta. O de um download pela metade é apagado.", "A finished file stays in the folder. That of a half done download is deleted.")).clicked() {
                        drop_it = Some((i.id, true));
                    }
                    let run = matches!(i.status, St::Queued | St::Downloading);
                    if (run || i.status == St::Paused) && ui::button(ui, t.t("downloads.cancel"), true).on_hover_text(t.tx("Apaga o que já foi baixado deste arquivo.", "Deletes what was already downloaded of this file.")).clicked() {
                        drop_it = Some((i.id, false));
                    }
                    if run && ui::button(ui, t.t("downloads.pause"), true).clicked() {
                        e.pause(Some(i.id));
                    }
                    if matches!(i.status, St::Paused | St::Error | St::Canceled) && ui::button(ui, t.t("downloads.resume"), true).clicked() {
                        e.resume(Some(i.id));
                    }
                    if i.status == St::Completed
                        && let Some(f) = &i.file
                        && ui::button(ui, t.t("downloads.showInFolder"), true).clicked()
                    {
                        sys::show_in_folder(f);
                    }
                    let (k, c) = match i.status {
                        St::Queued => ("queued", P.muted),
                        St::Downloading => ("downloading", P.corona),
                        St::Paused => ("paused", P.warn),
                        St::Completed => ("completed", P.ok),
                        St::Error => ("error", P.bad),
                        St::Canceled => ("canceled", P.muted),
                    };
                    let k = format!("downloads.status.{k}");
                    let (s, c) = if i.status == St::Completed && i.page { (t.tx("Página da web", "Web page"), P.warn) } else { (t.t(&k), c) };
                    ui.label(RichText::new(s).color(c));
                });
            });
            let done = i.done();
            if matches!(i.status, St::Queued | St::Downloading | St::Paused) {
                // each piece fills on its own
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 5.0), egui::Sense::hover());
                let p = ui.painter();
                p.rect_filled(r, 2.0, P.raised);
                for x in &i.pieces {
                    let at = |b: u64| r.left() + r.width() * (b as f64 / i.size.max(1) as f64) as f32;
                    p.rect_filled(egui::Rect::from_x_y_ranges(at(x.start)..=at(x.start + x.done), r.y_range()), 1.0, P.corona);
                }
                if i.pieces.is_empty() && i.size > 0 {
                    p.rect_filled(egui::Rect::from_min_size(r.min, vec2(r.width() * (done as f32 / i.size as f32), 5.0)), 1.0, P.corona);
                }
                let mut s = format!("{} / {}", t.bytes(done as f64), if i.size > 0 { t.bytes(i.size as f64) } else { "--".into() });
                if i.size > 0 {
                    s += &format!("   {}%", t.num(done as f64 * 100.0 / i.size as f64, 1));
                }
                if i.status == St::Downloading {
                    s += &format!("   {}/s", t.bytes(i.speed));
                    if i.speed > 1.0 && i.size > done {
                        let n = ((i.size - done) as f64 / i.speed) as u64;
                        s += &format!("   {} {}", t.tx("falta", "left"), if n < 60 { format!("{n} s") } else if n < 3600 { format!("{} min", n / 60) } else { format!("{} h {} min", n / 3600, n % 3600 / 60) });
                    }
                    if !i.resumable && done > 0 {
                        s += &format!("   ({})", t.t("downloads.noResume"));
                    }
                }
                ui.label(RichText::new(s).font(theme::mono(11.5)).color(P.muted));
            }
            if let (St::Completed, Some(f)) = (i.status, &i.file) {
                let sum = if i.sha256.is_empty() { "" } else { t.tx("   SHA-256 conferido", "   SHA-256 checked") };
                ui.label(RichText::new(format!("{}   {}{sum}", f.display(), t.bytes(i.size as f64))).font(theme::mono(11.0)).color(P.muted));
                if i.page {
                    ui.colored_label(P.warn, t.tx("O servidor mandou uma página da web, e não um arquivo. O link pode pedir login ou abrir a página do download: abra-o no navegador e copie o link do arquivo.", "The server sent a web page, not a file. The link may ask for a login or open the download page: open it in the browser and copy the link of the file."));
                }
            }
            if let Some(m) = i.error.as_ref().filter(|_| i.status == St::Downloading) {
                ui.colored_label(P.warn, format!("{} {}", m.of(t), t.tx("Tentando de novo...", "Trying again...")));
            }
            if let Some(m) = i.error.as_ref().filter(|_| i.status == St::Error) {
                ui.label(RichText::new(m.of(t)).color(P.bad));
            }
        });
        drop_it
    }
}

impl dh_core::Page for Downloads {
    /// What was in the queue goes on when the app opens.
    fn start(&mut self, ctx: &egui::Context) {
        self.open(ctx);
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        ui::title(ui, t.t("downloads.title"), t.t("downloads.subtitle"));
        let Some(e) = self.e.clone() else {
            match self.load.poll() {
                Some(Ok(e)) => self.e = Some(e),
                _ if !self.load.running() => self.open(ui.ctx()),
                _ => _ = dh_core::ui::spinner(ui),
            }
            ui.ctx().request_repaint();
            return;
        };
        let (items, outside, save_error) = {
            let s = lock(&e.s);
            (s.d.items.clone(), !s.inside, s.save_error.clone())
        };
        ui::card(ui, |ui| {
            let l = ui.label(t.t("downloads.addLabel"));
            ui.add(TextEdit::multiline(&mut self.urls).font(theme::mono(12.0)).hint_text("https://").desired_rows(3).desired_width(f32::INFINITY)).labelled_by(l.id);
            if ui::primary(ui, t.t("downloads.start"), !self.urls.trim().is_empty()).clicked() {
                self.add(t);
            }
            match &self.msg {
                Some(Ok(m)) => _ = ui.label(RichText::new(m).color(P.ok)),
                Some(Err(m)) => _ = ui.label(RichText::new(m).color(P.bad)),
                None => {}
            }
            dh_core::ui::fold(t.t("downloads.showAdvanced")).show(ui, |ui| {
                let one = self.urls.split_whitespace().count() <= 1;
                let line = |ui: &mut Ui, l: &str, s: &mut String, on: bool| {
                    let l = ui.label(RichText::new(l).color(P.muted));
                    ui.add_enabled(on, TextEdit::singleline(s).desired_width(f32::INFINITY)).labelled_by(l.id);
                };
                line(ui, t.t("downloads.fileName"), &mut self.new.name, one);
                line(ui, &format!("SHA-256 ({})", t.t("downloads.optional")), &mut self.new.sha256, one);
                line(ui, &format!("Referer ({})", t.t("downloads.optional")), &mut self.new.referer, true);
                ui.horizontal(|ui| {
                    let auto = t.t("downloads.auto").to_string();
                    let max = lock(&e.s).d.settings.max_connections;
                    let l = ui.label(t.t("downloads.connections"));
                    ui.add(DragValue::new(&mut self.new.connections).range(0..=max).custom_formatter(move |v, _| if v == 0.0 { auto.clone() } else { v.to_string() })).labelled_by(l.id);
                    let l = ui.label(t.t("downloads.speedLimit"));
                    ui.add(DragValue::new(&mut self.new.limit_kb).range(0..=10_000_000)).labelled_by(l.id);
                });
            });
        });
        ui.horizontal(|ui| {
            let any = |s: &[St]| items.iter().any(|i| s.contains(&i.status));
            if ui::button(ui, t.t("downloads.resumeAll"), any(&[St::Paused, St::Error])).clicked() {
                e.resume(None);
            }
            if ui::button(ui, t.t("downloads.pauseAll"), any(&[St::Queued, St::Downloading])).clicked() {
                e.pause(None);
            }
            if ui::button(ui, t.t("downloads.clearFinished"), any(&[St::Completed, St::Canceled])).clicked() {
                e.edit(|s| s.d.items.retain(|i| !matches!(i.status, St::Completed | St::Canceled)));
            }
            if ui::button(ui, t.t("downloads.settings"), true).clicked() {
                self.set = if self.set.is_some() { None } else { Some(lock(&e.s).d.settings.clone()) };
            }
            let speed: f64 = items.iter().filter(|i| i.status == St::Downloading).map(|i| i.speed).sum::<f64>() + 0.0; // the sum of nothing is -0
            ui.label(RichText::new(format!("{}/s", t.bytes(speed))).font(theme::mono(12.5)).color(P.soft));
        });
        self.settings(ui, t);
        if let Some(m) = save_error {
            ui::notice(ui, P.bad, m.of(t));
        }
        if outside {
            ui::notice(ui, P.warn, t.tx("Fora do horário escolhido: os downloads esperam a próxima janela.", "Outside the chosen hours: downloads wait for the next window."));
        }
        if items.is_empty() {
            ui::card(ui, |ui| ui.label(RichText::new(t.t("downloads.empty")).color(P.muted)));
        }
        for i in items.iter().rev() {
            if let Some((id, forget)) = self.item(ui, t, &e, i) {
                if i.status != St::Completed && i.done() > 0 {
                    self.ask = Some((id, forget));
                } else {
                    e.cancel(id, forget);
                }
            }
        }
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
        assert_eq!((auto(0), auto(5 * MB), auto(3000 * MB)), (1, 4, 16));
        assert_eq!(unique(Path::new("d"), "a.zip", |p| p.ends_with("a.zip")), Path::new("d").join("a (1).zip"));
        assert!(inside(1430, "23:00", "07:00") && inside(10, "23:00", "07:00") && !inside(720, "23:00", "07:00"));
        assert!(!inside(420, "01:00", "07:00") && inside(5, "x", "07:00"));
        assert!(check_url("file:///c:/x").is_err() && check_url("javascript:1").is_err() && check_url("https://a/b").is_ok());
        let th = Throttle::default();
        assert_eq!(th.take(1000, 1000), Duration::ZERO);
        assert!(th.take(1000, 1000) > Duration::from_millis(900));
    }

    /// A small web server of the test, on 127.0.0.1 only. `drops`: how many answers are cut in the middle.
    struct Web {
        port: u16,
        asked: Arc<Mutex<Vec<String>>>,
        drops: Arc<AtomicU64>,
    }
    fn web(data: Vec<u8>, ranges: bool) -> Web {
        serve(TcpListener::bind("127.0.0.1:0").unwrap(), data, ranges, "application/octet-stream")
    }
    fn serve(l: TcpListener, data: Vec<u8>, ranges: bool, kind: &'static str) -> Web {
        let w = Web { port: l.local_addr().unwrap().port(), asked: Default::default(), drops: Default::default() };
        let (asked, drops, data) = (w.asked.clone(), w.drops.clone(), Arc::new(data));
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let (asked, drops, data) = (asked.clone(), drops.clone(), data.clone());
                std::thread::spawn(move || {
                    let mut b = vec![0; 8192];
                    let n = c.read(&mut b).unwrap_or(0);
                    let req = String::from_utf8_lossy(&b[..n]).to_lowercase();
                    lock(&asked).push(req.clone());
                    let range = req.lines().find_map(|l| l.strip_prefix("range: bytes=")).filter(|_| ranges).and_then(|r| r.trim().split_once('-')).map(|(a, b)| (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap()));
                    let (head, body) = match range {
                        Some((a, b)) => (format!("206 Partial Content\r\nContent-Range: bytes {a}-{b}/{}\r\nETag: \"v1\"", data.len()), &data[a..=b]),
                        None => ("200 OK".into(), &data[..]),
                    };
                    let _ = write!(c, "HTTP/1.1 {head}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nContent-Disposition: attachment; filename=\"..\\dado.bin\"\r\nConnection: close\r\n\r\n", body.len());
                    let cut = body.len() > 1 && drops.try_update(Relaxed, Relaxed, |d| d.checked_sub(1)).is_ok();
                    let _ = c.write_all(&body[..if cut { body.len() / 2 } else { body.len() }]);
                });
            }
        });
        w
    }
    struct Lab(PathBuf, Arc<Engine>);
    impl Drop for Lab {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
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
