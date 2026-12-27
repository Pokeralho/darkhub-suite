//! Link with the DarkHub Vault browser extension: which entry fits which page, the protocol, the pairings and the loopback server.
//!
//! The browser starts `DarkHub.VaultBridgeHost.exe`, which finds port and secret in `bridge.cfg` and relays frames to this server
//! (127.0.0.1 only). Host and app prove to each other that they know the secret, the extension must be paired by the user, and a
//! password leaves only on request, for the page that asks, while the vault is open.
use crate::devtools::hex;
use crate::vault::{Draft, Entry, Secret, Vault, below};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Digest;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};
use url::Url;
use zeroize::{Zeroize, Zeroizing};

/// Suffixes of more than one label that matter in practice: registries of a country and hosts where every subdomain has another owner.
const SUFFIXES: [&str; 188] = [
    "gov.uk", "ltd.uk", "plc.uk", "me.uk", "nhs.uk", "police.uk", "sch.uk", "blog.br", "eco.br", "emp.br", "eng.br", "esp.br", "etc.br", "eti.br", "far.br", "fot.br",
    "inf.br", "jor.br", "jus.br", "leg.br", "med.br", "mp.br", "nom.br", "ong.br", "ppg.br", "pro.br", "psi.br", "qsl.br", "rec.br", "srv.br", "tmp.br", "tur.br", "tv.br",
    "vet.br", "wiki.br", "app.br", "dev.br", "log.br", "art.br", "adv.br", "arq.br", "bio.br", "cim.br", "cng.br", "cnt.br", "ecn.br", "fnd.br", "fst.br", "g12.br", "ggf.br",
    "imb.br", "ind.br", "lel.br", "mat.br", "mus.br", "not.br", "ntr.br", "odo.br", "slg.br", "taxi.br", "teo.br", "trd.br", "zlg.br", "b.br", "def.br", "coop.br",
    "radio.br", "seg.br", "agr.br", "am.br", "tc.br", "sp.gov.br", "rj.gov.br", "mg.gov.br", "id.au", "asn.au", "csiro.au", "gen.nz", "geek.nz", "school.nz", "kiwi.nz",
    "gob.mx", "gob.ar", "gob.es", "nom.es", "gouv.fr", "asso.fr", "nom.fr", "nic.in", "firm.in", "gen.in", "ind.in", "res.in", "or.kr", "go.kr", "ne.kr", "re.kr", "pe.kr",
    "ed.jp", "go.jp", "lg.jp", "ad.jp", "gr.jp", "idv.tw", "idv.hk", "k12.tr", "av.tr", "bel.tr", "dr.tr", "gen.tr", "pol.tr", "tel.tr", "tv.tr", "web.tr", "github.io",
    "githubusercontent.com", "gitlab.io", "bitbucket.io", "pages.dev", "workers.dev", "vercel.app", "now.sh", "netlify.app", "netlify.com", "herokuapp.com", "herokussl.com",
    "blogspot.com", "blogspot.com.br", "appspot.com", "web.app", "firebaseapp.com", "azurewebsites.net", "azurestaticapps.net", "cloudapp.net", "cloudapp.azure.com",
    "trafficmanager.net", "cloudfront.net", "s3.amazonaws.com", "elasticbeanstalk.com", "amplifyapp.com", "onrender.com", "fly.dev", "glitch.me", "repl.co", "replit.app",
    "replit.dev", "ngrok.io", "ngrok-free.app", "ngrok.app", "duckdns.org", "ddns.net", "no-ip.org", "dynu.net", "myshopify.com", "wordpress.com", "wpcomstaging.com",
    "tumblr.com", "wixsite.com", "squarespace.com", "weebly.com", "webflow.io", "carrd.co", "neocities.org", "surge.sh", "readthedocs.io", "gitbook.io", "notion.site",
    "sharepoint.com", "myftp.org", "dyndns.org", "beget.app", "deno.dev", "railway.app", "up.railway.app", "translate.goog", "run.app", "cloudfunctions.net", "lovable.app",
    "framer.app", "framer.website", "itch.io", "substack.com", "mystrikingly.com", "jimdosite.com", "ucoz.net", "free.fr", "hopto.org", "zapto.org",
];
/// Second labels that are public registries under a two-letter country (com.br, co.uk...).
const GENERIC: [&str; 14] = ["com", "net", "org", "gov", "edu", "co", "ac", "ne", "or", "go", "mil", "gob", "nic", "sch"];

fn is_ip(h: &str) -> bool {
    h.contains(':') || h.parse::<std::net::Ipv4Addr>().is_ok()
}
fn is_loopback(h: &str) -> bool {
    h == "localhost" || h.ends_with(".localhost") || h == "[::1]" || h.parse::<std::net::Ipv4Addr>().is_ok_and(|i| i.is_loopback())
}

/// eTLD+1. None for addresses, localhost, single labels and public suffixes themselves.
pub fn registrable(host: &str) -> Option<&str> {
    let h = host.strip_suffix('.').unwrap_or(host);
    if is_ip(h) || is_loopback(h) {
        return None;
    }
    let l: Vec<&str> = h.split('.').collect();
    if l.len() < 2 || l.contains(&"") {
        return None;
    }
    let tail = |n: usize| &h[h.len() - (l[l.len() - n..].iter().map(|x| x.len() + 1).sum::<usize>() - 1)..];
    let mut n = (2..=l.len().min(3)).rev().find(|n| SUFFIXES.contains(&tail(*n))).unwrap_or(1);
    if n == 1 && l[l.len() - 1].len() == 2 && GENERIC.contains(&l[l.len() - 2]) {
        n = 2;
    }
    if l.len() > n { Some(tail(n + 1)) } else { None }
}

pub struct Site {
    /// None: the entry was saved without `https://`.
    https: Option<bool>,
    pub host: String,
    pub port: Option<u16>,
}

fn page(raw: &str) -> Option<Site> {
    let u = if raw.len() <= 2048 { Url::parse(raw).ok()? } else { return None };
    if !matches!(u.scheme(), "http" | "https") || !u.username().is_empty() || u.password().is_some() {
        return None;
    }
    Some(Site { https: Some(u.scheme() == "https"), host: u.host_str()?.to_lowercase(), port: u.port_or_known_default() })
}

/// The free text of an entry. "Gmail" is a name, not a site, and never matches.
pub fn entry_site(raw: &str) -> Option<Site> {
    let s = raw.trim();
    if s.is_empty() || s.len() > 2048 || s.contains(char::is_whitespace) {
        return None;
    }
    let scheme = s.split_once("://").is_some_and(|(a, _)| a.starts_with(|c: char| c.is_ascii_alphabetic()) && a.bytes().all(|c| c.is_ascii_alphanumeric() || b"+.-".contains(&c)));
    let u = Url::parse(&if scheme { s.to_string() } else { format!("https://{s}") }).ok()?;
    let host = u.host_str()?.to_lowercase();
    if !matches!(u.scheme(), "http" | "https") || !(host.contains('.') || is_loopback(&host) || is_ip(&host)) {
        return None;
    }
    Some(Site { https: scheme.then_some(u.scheme() == "https"), host, port: u.port() })
}

/// Some(true): same host and port. Some(false): another host of the same domain. None: not for this page.
fn fits(entry: &Site, page: &Site) -> Option<bool> {
    let https = page.https == Some(true);
    // a page without encryption gets only what was saved for http://; what was saved as https:// never goes there
    if !https && (entry.https == Some(true) || entry.https.is_none() && !is_loopback(&page.host)) {
        return None;
    }
    if entry.port.unwrap_or(if https { 443 } else { 80 }) != page.port? {
        return None;
    }
    let www = |h: &str| h.strip_prefix("www.").unwrap_or(h).to_string();
    if www(&entry.host) == www(&page.host) {
        return Some(true);
    }
    (https && registrable(&entry.host).is_some_and(|a| registrable(&page.host) == Some(a))).then_some(false)
}

fn matching<'a>(all: &'a [Entry], url: &str) -> Vec<(&'a Entry, String, bool)> {
    let Some(p) = page(url) else { return vec![] };
    let mut v: Vec<_> = all.iter().filter_map(|e| { let s = entry_site(&e.site)?; let m = fits(&s, &p)?; Some((e, s.host, m)) }).collect();
    v.sort_by_key(|(e, _, exact)| (!exact, e.username.to_lowercase()));
    v.truncate(20);
    v
}

fn same_site(a: &str, b: &str) -> bool {
    let (Some(a), Some(b)) = (page(a), page(b)) else { return false };
    a.host == b.host || registrable(&a.host).is_some_and(|x| registrable(&b.host) == Some(x))
}

// ---- protocol ----

const MAX_IN: usize = 64 << 10;
const CALLERS: [&str; 2] = ["chromium:dpibeiimcolhiofphhncmjbejgcfblgh", "gecko:vault@darkhub.app"];
pub const HOST_NAME: &str = "com.darkhub.vault";

fn random_hex(n: usize) -> String {
    let mut b = vec![0; n];
    getrandom::fill(&mut b).expect("Windows provides random bytes");
    hex(&b)
}
fn is_hex(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
fn proof(secret: &str, who: &str, h: &str, s: &str) -> Hmac<sha2::Sha256> {
    Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC takes keys of any length").chain_update(format!("{who}|{h}|{s}"))
}

/// Nonce of the host and who started it, from its first frame.
fn hello(frame: &[u8]) -> Option<(String, String)> {
    let p: Vec<&str> = std::str::from_utf8(frame).ok().filter(|f| f.len() <= 8192)?.split(' ').collect();
    let ["DHVB1", "H", nonce, args] = p[..] else { return None };
    let args = String::from_utf8(B64.decode(args).ok()?).ok()?;
    let caller = args.split('\n').take(8).find_map(|a| {
        if let Some(id) = a.strip_prefix("chrome-extension://") {
            let id = id.strip_suffix('/').unwrap_or(id);
            return (id.len() == 32 && id.bytes().all(|c| (b'a'..=b'p').contains(&c))).then(|| format!("chromium:{id}"));
        }
        CALLERS.contains(&format!("gecko:{a}").as_str()).then(|| format!("gecko:{a}"))
    })?;
    (is_hex(nonce, 32) && CALLERS.contains(&caller.as_str())).then(|| (nonce.to_string(), caller))
}

enum Ask {
    Ping,
    Status,
    Pair { name: String, browser: String },
    Cancel,
    Auth { id: String, token: String },
    Unpair,
    Query { url: String, top: String },
    Fill { url: String, top: String, entry: String },
    Check { url: String, username: String, password: Secret },
    Save { url: String, username: String, password: Secret },
}

/// Checks a frame of the extension. The error goes back with the id, when there is one.
fn parse(frame: &[u8]) -> Result<(Value, Ask), (Value, &'static str)> {
    let mut m: Value = serde_json::from_slice(frame).map_err(|_| (Value::Null, "bad_json"))?;
    if !m.is_object() {
        return Err((Value::Null, "bad_message"));
    }
    let id = m["id"].take();
    let name = |s: &str, extra: &[u8], max: usize| (1..=max).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric() || extra.contains(&c));
    if !(id.as_u64().is_some_and(|n| n < 1 << 31) || id.as_str().is_some_and(|s| name(s, b"_-", 64))) {
        return Err((Value::Null, "bad_id"));
    }
    let plain = |v: &Value, d: &str, max: usize| -> Option<String> {
        let s = if v.is_null() { d } else { v.as_str()? }.trim();
        (s.encode_utf16().count() <= max && !s.contains(|c: char| c < ' ' || c == '\x7f')).then(|| s.to_string())
    };
    let url = |v: &Value| v.as_str().filter(|s| s.len() <= 2048 && Url::parse(s).is_ok_and(|u| matches!(u.scheme(), "http" | "https"))).map(str::to_string);
    let top = |m: &Value| if m["topUrl"].is_null() { url(&m["url"]) } else { url(&m["topUrl"]) };
    let ask = (|| {
        Some(match m["type"].as_str().unwrap_or("") {
            "ping" => Ask::Ping,
            "status" => Ask::Status,
            "pair.cancel" => Ask::Cancel,
            "unpair" => Ask::Unpair,
            "pair.request" => Ask::Pair {
                name: plain(&m["clientName"], "Browser", 64).filter(|n| !n.is_empty())?,
                browser: m["browser"].as_str().filter(|b| ["chrome", "edge", "firefox", "brave", "opera"].contains(b)).unwrap_or("other").into(),
            },
            "auth" => Ask::Auth { id: m["clientId"].as_str().filter(|s| is_hex(s, 32))?.into(), token: m["token"].as_str().filter(|s| is_hex(s, 64))?.into() },
            "logins.query" => Ask::Query { url: url(&m["url"])?, top: top(&m)? },
            "logins.fill" => Ask::Fill { url: url(&m["url"])?, top: top(&m)?, entry: m["entryId"].as_str().filter(|s| name(s, b"-", 64))?.into() },
            t @ ("logins.check" | "logins.save") => {
                let save = t == "logins.save";
                let (url, username) = (url(&m["url"])?, plain(&m["username"], "", 256)?);
                let Value::String(p) = m["password"].take() else { return None };
                let password: Secret = p.into();
                if password.is_empty() || password.encode_utf16().count() > 1024 {
                    return None;
                }
                if save { Ask::Save { url, username, password } } else { Ask::Check { url, username, password } }
            }
            _ => return None,
        })
    })();
    const TYPES: [&str; 10] = ["ping", "status", "pair.cancel", "unpair", "pair.request", "auth", "logins.query", "logins.fill", "logins.check", "logins.save"];
    match ask {
        Some(a) => Ok((id, a)),
        None => Err((id, if TYPES.contains(&m["type"].as_str().unwrap_or("")) { "invalid_params" } else { "unknown_type" })),
    }
}

// ---- limits ----

/// Tokens and time to refill them all.
const LIMITS: [(&str, f64, f64); 7] = [("query", 60.0, 60.0), ("fill", 20.0, 60.0), ("check", 20.0, 60.0), ("save", 6.0, 60.0), ("pair", 3.0, 600.0), ("auth", 10.0, 600.0), ("frames", 120.0, 60.0)];
#[derive(Default)]
struct Limits(HashMap<(&'static str, String), (f64, Instant)>);
impl Limits {
    fn left(&mut self, kind: &'static str, key: &str, now: Instant) -> &mut f64 {
        let (_, cap, per) = LIMITS.iter().find(|l| l.0 == kind).expect("known limit");
        let b = self.0.entry((kind, key.to_string())).or_insert((*cap, now));
        *b = ((b.0 + (now - b.1).as_secs_f64() * cap / per).min(*cap), now);
        &mut b.0
    }
    fn take(&mut self, kind: &'static str, key: &str) -> bool {
        let n = self.left(kind, key, Instant::now());
        let ok = *n >= 1.0;
        if ok {
            *n -= 1.0;
        }
        ok
    }
}

// ---- pairings ----

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Client {
    pub id: String,
    /// The token itself is only in the browser.
    token_hash: String,
    pub name: String,
    pub browser: String,
    caller: String,
    pub created_at: i64,
    pub last_seen_at: Option<i64>,
}
#[derive(Serialize, Deserialize, Default)]
struct Pairings {
    version: u32,
    clients: Vec<Client>,
}
const MAX_CLIENTS: usize = 16;

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
fn sha(s: &str) -> String {
    hex(&sha2::Sha256::digest(s))
}
/// Without telling, by the time it takes, how much was right.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |n, (x, y)| n | (x ^ y)) == 0
}

// ---- server ----

pub enum Question {
    Pair { code: String, name: String, browser: String },
    Save { host: String, username: String, update: bool, client: String },
}
/// Asks the user and returns the answer; gives up when the flag turns true.
pub type Asker = Box<dyn Fn(Question, &AtomicBool) -> bool + Send + Sync>;

struct Session {
    out: TcpStream,
    client: Option<String>,
    caller: String,
    /// The question of this connection, to give it up when it closes.
    prompt: Option<Arc<AtomicBool>>,
}

#[derive(Default)]
struct State {
    clients: Vec<Client>,
    limits: Limits,
    sessions: HashMap<u64, Session>,
    next: u64,
    prompt: Option<Arc<AtomicBool>>,
}

pub struct Bridge {
    dir: PathBuf,
    vault: Arc<Mutex<Vault>>,
    ask: Asker,
    /// Something the screen shows changed.
    changed: Box<dyn Fn() + Send + Sync>,
    state: Mutex<State>,
    /// Port and stop flag while it listens.
    listening: Mutex<Option<(u16, Arc<AtomicBool>)>>,
}

const PROMPT: Duration = Duration::from_secs(120);

/// A thread that panicked must not take the vault or the bridge with it.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
/// The same without waiting, for the screen. None: another thread is using it now.
pub fn free<T>(m: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    match m.try_lock() {
        Ok(g) => Some(g),
        Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

fn read_frame(s: &mut TcpStream, until: Option<Instant>) -> Option<Zeroizing<Vec<u8>>> {
    let mut fill = |b: &mut [u8]| {
        let mut n = 0;
        while n < b.len() {
            if let Some(u) = until {
                s.set_read_timeout(Some(u.checked_duration_since(Instant::now()).filter(|d| !d.is_zero())?)).ok()?;
            }
            match s.read(&mut b[n..]) {
                Ok(0) => return None,
                Ok(k) => n += k,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return None,
            }
        }
        Some(())
    };
    let mut len = [0; 4];
    fill(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len == 0 || len > MAX_IN {
        return None;
    }
    let mut b = Zeroizing::new(vec![0; len]);
    fill(&mut b)?;
    Some(b)
}

fn write_frame(mut s: &TcpStream, body: &[u8]) -> std::io::Result<()> {
    let mut b = Zeroizing::new(Vec::with_capacity(body.len() + 4));
    b.extend((body.len() as u32).to_le_bytes());
    b.extend(body);
    s.write_all(&b)
}

fn error(e: &str) -> Value {
    json!({ "ok": false, "error": e })
}

impl Bridge {
    pub fn new(dir: PathBuf, vault: Arc<Mutex<Vault>>, ask: Asker, changed: Box<dyn Fn() + Send + Sync>) -> Arc<Self> {
        let clients = std::fs::read(dir.join("pairings.json")).ok().and_then(|b| serde_json::from_slice::<Pairings>(&b).ok()).unwrap_or_default().clients;
        let state = State { clients: clients.into_iter().filter(|c| is_hex(&c.id, 32) && is_hex(&c.token_hash, 64)).collect(), ..Default::default() };
        Arc::new(Self { dir, vault, ask, changed, state: Mutex::new(state), listening: Mutex::default() })
    }

    pub fn start(self: &Arc<Self>) -> std::io::Result<()> {
        let mut l = lock(&self.listening);
        if l.is_some() {
            return Ok(());
        }
        let secret = random_hex(32);
        let sock = TcpListener::bind(("127.0.0.1", 0))?;
        let port = sock.local_addr()?.port();
        dh_core::settings::write_atomic(&self.dir.join("bridge.cfg"), format!("port={port}\nsecret={secret}\n").as_bytes())?;
        let stop = Arc::new(AtomicBool::new(false));
        *l = Some((port, stop.clone()));
        let me = self.clone();
        std::thread::spawn(move || {
            for s in sock.incoming() {
                if stop.load(Relaxed) {
                    return;
                }
                match s {
                    Ok(s) => {
                        let (me, secret) = (me.clone(), secret.clone());
                        std::thread::spawn(move || me.serve(s, &secret));
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
        });
        Ok(())
    }

    pub fn stop(&self) {
        let Some((port, stop)) = lock(&self.listening).take() else { return };
        let _ = std::fs::remove_file(self.dir.join("bridge.cfg")); // left behind, it only points to a closed port
        stop.store(true, Relaxed);
        let _ = TcpStream::connect(("127.0.0.1", port)); // wakes the thread that accepts
        let mut st = lock(&self.state);
        if let Some(p) = st.prompt.take() {
            p.store(true, Relaxed);
        }
        for s in st.sessions.values() {
            let _ = s.out.shutdown(Shutdown::Both);
        }
    }

    /// For the screen: whether it listens, and the paired browsers, each with whether it is connected now. None: ask again,
    /// another thread is writing to a browser.
    pub fn look(&self) -> Option<(bool, Vec<(Client, bool)>)> {
        let on = free(&self.listening)?.is_some();
        let st = free(&self.state)?;
        Some((on, st.clients.iter().map(|c| (c.clone(), st.sessions.values().any(|s| s.client.as_ref() == Some(&c.id)))).collect()))
    }

    pub fn revoke(&self, id: &str) -> std::io::Result<()> {
        let mut st = lock(&self.state);
        st.clients.retain(|c| c.id != id);
        for s in st.sessions.values_mut().filter(|s| s.client.as_deref() == Some(id)) {
            s.client = None;
            let _ = write_frame(&s.out, br#"{"type":"revoked"}"#);
            let _ = s.out.shutdown(Shutdown::Both);
        }
        self.save(&st)
    }

    fn save(&self, st: &State) -> std::io::Result<()> {
        dh_core::settings::write_atomic(&self.dir.join("pairings.json"), &serde_json::to_vec_pretty(&Pairings { version: 1, clients: st.clients.clone() })?)
    }

    fn send(&self, sid: u64, v: &Value) {
        let body = Zeroizing::new(serde_json::to_vec(v).unwrap_or_default());
        if let Some(s) = lock(&self.state).sessions.get(&sid) {
            if write_frame(&s.out, &body).is_err() {
                let _ = s.out.shutdown(Shutdown::Both);
            }
        }
    }

    fn serve(self: Arc<Self>, mut s: TcpStream, secret: &str) {
        let Ok(out) = s.try_clone() else { return };
        let sid = {
            let mut st = lock(&self.state);
            if st.sessions.len() >= 8 {
                return;
            }
            st.next += 1;
            let sid = st.next;
            st.sessions.insert(sid, Session { out, client: None, caller: String::new(), prompt: None });
            sid
        };
        // a browser that stops reading must not hold everything else
        let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
        if self.handshake(&mut s, secret, sid).is_some() {
            let _ = s.set_read_timeout(None);
            let mut failures = 0;
            while let Some(f) = read_frame(&mut s, None) {
                self.frame(sid, &f, &mut failures);
                if failures >= 3 {
                    break;
                }
            }
        }
        let _ = s.shutdown(Shutdown::Both);
        let mut st = lock(&self.state);
        if let Some(p) = st.sessions.remove(&sid).and_then(|s| s.prompt) {
            p.store(true, Relaxed);
        }
        st.limits.0.retain(|k, _| k.1 != sid.to_string());
        drop(st);
        (self.changed)();
    }

    /// A failure only closes the connection: any web page can open sockets here, and a lockout would let it turn the bridge off.
    fn handshake(&self, s: &mut TcpStream, secret: &str, sid: u64) -> Option<()> {
        let until = Some(Instant::now() + Duration::from_secs(5));
        let (nh, caller) = hello(&read_frame(s, until)?)?;
        let ns = random_hex(16);
        write_frame(s, format!("DHVB1 S {ns} {}", hex(&proof(secret, "S", &nh, &ns).finalize().into_bytes())).as_bytes()).ok()?;
        let f = read_frame(s, until)?;
        let given = std::str::from_utf8(&f).ok()?.strip_prefix("DHVB1 C ").filter(|g| is_hex(g, 64))?;
        if !same(given, &hex(&proof(secret, "C", &nh, &ns).finalize().into_bytes())) {
            return None;
        }
        lock(&self.state).sessions.get_mut(&sid)?.caller = caller;
        write_frame(s, br#"{"type":"bridge.ready","v":1}"#).ok()
    }

    fn frame(self: &Arc<Self>, sid: u64, f: &[u8], failures: &mut u32) {
        if !lock(&self.state).limits.take("frames", &sid.to_string()) {
            return self.send(sid, &json!({ "type": "error", "error": "rate_limited" }));
        }
        let (id, ask) = match parse(f) {
            Ok(x) => x,
            Err((id, e)) => return self.send(sid, &json!({ "id": id, "ok": false, "error": e })),
        };
        let with_id = move |mut v: Value| {
            v["id"] = id.clone();
            v
        };
        match ask {
            // these wait for the user, so the next frames ("pair.cancel") must not wait for them
            Ask::Pair { name, browser } => {
                let me = self.clone();
                std::thread::spawn(move || me.pair(sid, name, browser, with_id));
            }
            Ask::Save { url, username, password } => {
                let me = self.clone();
                std::thread::spawn(move || {
                    let r = me.save_login(sid, &url, username, password);
                    me.send(sid, &with_id(r));
                });
            }
            a => {
                let mut r = with_id(self.answer(sid, a, failures));
                self.send(sid, &r);
                if let Some(Value::String(p)) = r.get_mut("password") {
                    p.zeroize();
                }
            }
        }
    }

    /// The paired client of the connection, when it may see logins now.
    fn allowed(&self, sid: u64, limit: &'static str) -> Result<Client, Value> {
        let mut st = lock(&self.state);
        let cid = st.sessions.get(&sid).and_then(|s| s.client.clone()).ok_or_else(|| error("not_paired"))?;
        let c = st.clients.iter().find(|c| c.id == cid).cloned().ok_or_else(|| error("not_paired"))?;
        if !lock(&self.vault).unlocked() {
            return Err(error("locked"));
        }
        if !st.limits.take(limit, &cid) {
            return Err(error("rate_limited"));
        }
        Ok(c)
    }

    fn answer(&self, sid: u64, ask: Ask, failures: &mut u32) -> Value {
        let run = || -> Result<Value, Value> {
            Ok(match ask {
                Ask::Ping => json!({ "ok": true, "v": 1, "app": "DarkHub" }),
                Ask::Status => {
                    let paired = lock(&self.state).sessions.get(&sid).is_some_and(|s| s.client.is_some());
                    if paired { json!({ "ok": true, "paired": true, "unlocked": lock(&self.vault).unlocked() }) } else { json!({ "ok": true, "paired": false }) }
                }
                Ask::Cancel => {
                    if let Some(p) = lock(&self.state).sessions.get(&sid).and_then(|s| s.prompt.clone()) {
                        p.store(true, Relaxed);
                    }
                    json!({ "ok": true })
                }
                Ask::Auth { id, token } => {
                    let mut st = lock(&self.state);
                    if *st.limits.left("auth", "", Instant::now()) < 1.0 {
                        return Err(error("rate_limited"));
                    }
                    let caller = st.sessions.get(&sid).map(|s| s.caller.clone()).unwrap_or_default();
                    let hash = sha(&token); // always hashed: the time must not tell whether the id exists
                    let Some(c) = st.clients.iter_mut().find(|c| c.id == id && same(&c.token_hash, &hash) && c.caller == caller) else {
                        st.limits.take("auth", "");
                        *failures += 1;
                        return Err(error("auth_failed"));
                    };
                    c.last_seen_at = Some(now());
                    if let Some(s) = st.sessions.get_mut(&sid) {
                        s.client = Some(id);
                    }
                    let _ = self.save(&st); // only the date of the last use would be lost
                    drop(st);
                    (self.changed)();
                    json!({ "ok": true, "unlocked": lock(&self.vault).unlocked() })
                }
                Ask::Unpair => {
                    let mut st = lock(&self.state);
                    let id = st.sessions.get_mut(&sid).and_then(|s| s.client.take()).ok_or_else(|| error("not_paired"))?;
                    st.clients.retain(|c| c.id != id);
                    for s in st.sessions.values_mut().filter(|s| s.client.as_ref() == Some(&id)) {
                        s.client = None;
                    }
                    self.save(&st).map_err(|_| error("internal"))?;
                    drop(st);
                    (self.changed)();
                    json!({ "ok": true })
                }
                Ask::Query { url, top } => {
                    self.allowed(sid, "query")?;
                    if !same_site(&url, &top) {
                        return Err(error("cross_site_frame"));
                    }
                    let v = lock(&self.vault);
                    let l: Vec<_> = matching(v.entries(), &url).into_iter().map(|(e, host, exact)| json!({ "entryId": e.id, "username": e.username, "host": host, "match": if exact { "exact" } else { "domain" } })).collect();
                    json!({ "ok": true, "logins": l })
                }
                Ask::Fill { url, top, entry } => {
                    self.allowed(sid, "fill")?;
                    if !same_site(&url, &top) {
                        return Err(error("cross_site_frame"));
                    }
                    let v = lock(&self.vault);
                    // the same answer for an entry that does not exist and one of another site
                    let e = v.get(&entry).filter(|e| entry_site(&e.site).zip(page(&url)).is_some_and(|(s, p)| fits(&s, &p).is_some())).ok_or_else(|| error("not_found"))?;
                    json!({ "ok": true, "username": e.username, "password": e.password.as_str() })
                }
                Ask::Check { url, username, password } => {
                    self.allowed(sid, "check")?;
                    let v = lock(&self.vault);
                    let e = same_login(v.entries(), &url, &username);
                    json!({ "ok": true, "exists": e.is_some(), "same": e.is_some_and(|e| *e.password == *password) })
                }
                Ask::Pair { .. } | Ask::Save { .. } => error("internal"), // answered by `frame`
            })
        };
        run().unwrap_or_else(|e| e)
    }

    /// One question at a time. None: another one is open.
    fn reserve(&self, sid: u64) -> Option<Arc<AtomicBool>> {
        let flag = Arc::new(AtomicBool::new(false));
        let mut st = lock(&self.state);
        if st.prompt.is_some() {
            return None;
        }
        st.sessions.get_mut(&sid)?.prompt = Some(flag.clone());
        st.prompt = Some(flag.clone());
        Some(flag)
    }

    /// Given up after two minutes, when the connection closes or when the extension cancels.
    fn question(&self, sid: u64, flag: &Arc<AtomicBool>, q: Question) -> bool {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let f = flag.clone();
        std::thread::spawn(move || {
            if rx.recv_timeout(PROMPT) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                f.store(true, Relaxed);
            }
        });
        let yes = (self.ask)(q, flag) && !flag.load(Relaxed);
        drop(tx);
        let mut st = lock(&self.state);
        if st.prompt.as_ref().is_some_and(|p| Arc::ptr_eq(p, flag)) {
            st.prompt = None;
        }
        if let Some(s) = st.sessions.get_mut(&sid) {
            s.prompt = None;
        }
        yes
    }

    fn pair(&self, sid: u64, name: String, browser: String, with_id: impl Fn(Value) -> Value) {
        let mut st = lock(&self.state);
        let free = st.limits.take("pair", &sid.to_string()) && st.limits.take("pair", "");
        drop(st);
        if !free {
            return self.send(sid, &with_id(error("rate_limited")));
        }
        // taken before the answer: a "pair.cancel" sent right after it must find the question
        let Some(flag) = self.reserve(sid) else { return self.send(sid, &with_id(error("busy"))) };
        let code = format!("{:03} {:03}", below(1000), below(1000));
        let pairing = random_hex(8);
        // now, so the extension can show the code while the user is asked here
        self.send(sid, &with_id(json!({ "ok": true, "pending": true, "pairingId": pairing, "code": code })));
        let fail = |e: &str| json!({ "type": "pair.result", "pairingId": pairing, "ok": false, "error": e });
        let r = match self.question(sid, &flag, Question::Pair { code, name: name.clone(), browser: browser.clone() }) {
            false => fail("rejected"),
            true => {
                let mut st = lock(&self.state);
                let (id, token) = (random_hex(16), random_hex(32));
                match st.sessions.get(&sid).map(|s| s.caller.clone()) {
                    None => fail("rejected"),
                    Some(_) if st.clients.len() >= MAX_CLIENTS => fail("too_many_clients"),
                    Some(caller) => {
                        st.clients.push(Client { id: id.clone(), token_hash: sha(&token), name, browser, caller, created_at: now(), last_seen_at: Some(now()) });
                        if self.save(&st).is_err() {
                            st.clients.pop();
                            fail("internal")
                        } else {
                            if let Some(s) = st.sessions.get_mut(&sid) {
                                s.client = Some(id.clone());
                            }
                            json!({ "type": "pair.result", "pairingId": pairing, "ok": true, "clientId": id, "token": token })
                        }
                    }
                }
            }
        };
        self.send(sid, &r);
        (self.changed)();
    }

    fn save_login(&self, sid: u64, url: &str, username: String, password: Secret) -> Value {
        let c = match self.allowed(sid, "save") {
            Ok(c) => c,
            Err(e) => return e,
        };
        let Some(p) = page(url) else { return error("invalid_params") };
        let old = {
            let v = lock(&self.vault);
            let e = same_login(v.entries(), url, &username);
            if e.is_some_and(|e| *e.password == *password) {
                return json!({ "ok": true, "saved": false, "unchanged": true });
            }
            e.map(|e| e.id.clone())
        };
        let Some(flag) = self.reserve(sid) else { return error("busy") };
        if !self.question(sid, &flag, Question::Save { host: p.host, username: username.clone(), update: old.is_some(), client: c.name }) {
            return json!({ "ok": true, "saved": false });
        }
        let mut v = lock(&self.vault); // it may have locked while the question was open: then saving fails
        if !v.unlocked() {
            return error("locked");
        }
        let site = Url::parse(url).map(|u| u.origin().ascii_serialization()).unwrap_or_default();
        let old = old.filter(|id| v.get(id).is_some()); // deleted while the question was open: it comes back as a new one
        let r = match &old {
            Some(id) => v.set_password(id, password),
            None => v.add(Draft { site, username, password, ..Default::default() }),
        };
        drop(v);
        (self.changed)();
        if r.is_ok() { json!({ "ok": true, "saved": true, "updated": old.is_some() }) } else { error("internal") }
    }
}

fn same_login<'a>(all: &'a [Entry], url: &str, username: &str) -> Option<&'a Entry> {
    let p = page(url)?;
    all.iter().find(|e| e.username == username && entry_site(&e.site).is_some_and(|s| fits(&s, &p) == Some(true)))
}

// ---- registration in the browsers ----

pub const BROWSERS: [(&str, &str); 3] = [("chrome", r"Software\Google\Chrome"), ("edge", r"Software\Microsoft\Edge"), ("firefox", r"Software\Mozilla")];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Reg {
    No,
    Ours,
    /// Another program answers, usually the Electron edition.
    Other,
}

/// Where the browsers look. `root` is HKCU, or a throwaway key in tests.
pub struct Registry {
    pub root: winreg::RegKey,
    pub dir: PathBuf,
}
impl Registry {
    fn key(browser: &str) -> String {
        format!(r"{}\NativeMessagingHosts\{HOST_NAME}", BROWSERS.iter().find(|b| b.0 == browser).map_or("", |b| b.1))
    }
    fn manifest(&self, browser: &str) -> PathBuf {
        self.dir.join(format!("{HOST_NAME}.{browser}.json"))
    }
    fn value(&self, browser: &str) -> Option<String> {
        self.root.open_subkey(Self::key(browser)).ok()?.get_value("").ok()
    }
    pub fn status(&self, browser: &str) -> Reg {
        match self.value(browser) {
            None => Reg::No,
            Some(v) if v.eq_ignore_ascii_case(&self.manifest(browser).to_string_lossy()) => Reg::Ours,
            Some(_) => Reg::Other,
        }
    }
    fn previous(&self) -> HashMap<String, String> {
        std::fs::read(self.dir.join("previous.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Copies the shipped host next to `bridge.cfg` and points the browser to it. What was there is kept, to put back.
    pub fn register(&self, browser: &str, host: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let exe = self.dir.join("DarkHub.VaultBridgeHost.exe");
        if let Err(e) = std::fs::copy(host, &exe) {
            if !exe.exists() {
                return Err(e); // in use by an open browser is fine: it is the same program
            }
        }
        if let (Reg::Other, Some(v)) = (self.status(browser), self.value(browser)) {
            let mut p = self.previous();
            p.insert(browser.into(), v);
            dh_core::settings::write_atomic(&self.dir.join("previous.json"), &serde_json::to_vec_pretty(&p)?)?;
        }
        let mut m = json!({ "name": HOST_NAME, "description": "DarkHub Vault bridge", "path": exe, "type": "stdio" });
        if browser == "firefox" {
            m["allowed_extensions"] = json!([CALLERS[1].trim_start_matches("gecko:")]);
        } else {
            m["allowed_origins"] = json!([format!("chrome-extension://{}/", CALLERS[0].trim_start_matches("chromium:"))]);
        }
        dh_core::settings::write_atomic(&self.manifest(browser), &serde_json::to_vec_pretty(&m)?)?;
        self.root.create_subkey(Self::key(browser))?.0.set_value("", &self.manifest(browser).as_os_str())
    }

    /// The Electron edition is gone: browsers that still call it call this one, with the pairings they had.
    pub fn take_over(&self, old: &Path, host: &Path) -> std::io::Result<()> {
        let theirs = Self { root: self.root.open_subkey_with_flags("", winreg::enums::KEY_ALL_ACCESS)?, dir: old.into() };
        for (b, _) in BROWSERS {
            if theirs.status(b) == Reg::Ours {
                self.root.delete_subkey(Self::key(b))?; // gone, so it is not kept as something to put back
                self.register(b, host)?;
            }
        }
        Ok(())
    }

    pub fn unregister(&self, browser: &str) -> std::io::Result<()> {
        if self.status(browser) != Reg::Ours {
            return Ok(()); // it is not ours to remove
        }
        let mut p = self.previous();
        match p.remove(browser).filter(|v| Path::new(v).exists()) {
            Some(v) => self.root.create_subkey(Self::key(browser))?.0.set_value("", &v)?,
            None => self.root.delete_subkey(Self::key(browser))?,
        }
        dh_core::settings::write_atomic(&self.dir.join("previous.json"), &serde_json::to_vec_pretty(&p)?)?;
        let _ = std::fs::remove_file(self.manifest(browser)); // nothing points to it any more
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::tests::Dir;
    use crate::vault::{With, open_file};

    fn m(entry: &str, url: &str) -> Option<bool> {
        fits(&entry_site(entry)?, &page(url)?)
    }
    #[test]
    fn which_entry_fits_which_page() {
        for (e, u, want) in [
            ("example.com", "https://www.example.com/login", Some(true)), ("https://example.com", "https://mail.example.com", Some(false)),
            ("a.com.br", "https://b.a.com.br", Some(false)), ("a.com.br", "https://b.com.br", None),
            ("a.github.io", "https://b.github.io", None), ("github.io", "https://a.github.io", None),
            ("Gmail", "https://gmail.com", None), ("my bank", "https://bank.com", None), ("example.com", "http://example.com", None),
            ("https://example.com", "http://example.com", None), ("http://example.com", "http://example.com", Some(true)),
            ("http://example.com", "http://a.example.com", None), ("http://example.com", "https://example.com", Some(true)),
            ("example.com:8443", "https://example.com", None), ("example.com:8443", "https://example.com:8443", Some(true)),
            ("localhost:3000", "http://localhost:3000", Some(true)), ("10.0.0.1", "https://10.0.0.2", None), ("1.2.3.4", "https://9.2.3.4", None),
            ("example.com", "https://example.com.evil.net", None), ("example.com", "https://user:x@example.com", None),
            ("example.com", "file:///example.com", None), ("ação.com", "https://xn--ao-siap.com", Some(true)),
        ] {
            assert_eq!(m(e, u), want, "{e} | {u}");
        }
        assert_eq!(registrable("x.y.sp.gov.br"), Some("y.sp.gov.br"));
        assert_eq!((registrable("com.br"), registrable("a..b"), registrable("localhost")), (None, None, None));
        assert!(same_site("https://a.x.com", "https://b.x.com") && !same_site("https://a.pages.dev", "https://b.pages.dev"));
    }
    #[test]
    fn frames_from_outside_are_checked() {
        let e = |s: &str| parse(s.as_bytes()).err().map(|x| x.1);
        assert_eq!(e("x"), Some("bad_json"));
        assert_eq!(e("[]"), Some("bad_message"));
        assert_eq!(e(r#"{"type":"ping"}"#), Some("bad_id"));
        assert_eq!(e(r#"{"id":"a b","type":"ping"}"#), Some("bad_id"));
        assert_eq!(e(r#"{"id":1,"type":"format.c"}"#), Some("unknown_type"));
        assert_eq!(e(r#"{"id":1,"type":"logins.query","url":"ftp://x.com/aaaa"}"#), Some("invalid_params"));
        assert_eq!(e(r#"{"id":1,"type":"logins.save","url":"https://x.com","password":""}"#), Some("invalid_params"));
        assert_eq!(e(r#"{"id":1,"type":"pair.request","clientName":"a\nb"}"#), Some("invalid_params"));
        assert!(matches!(parse(br#"{"id":"q-1","type":"pair.request"}"#), Ok((_, Ask::Pair { name, browser })) if name == "Browser" && browser == "other"));
        assert!(hello(format!("DHVB1 H {} {}", "a".repeat(32), B64.encode("chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/")).as_bytes()).is_none());
    }
    #[test]
    fn limits_refill() {
        let mut l = Limits::default();
        assert!((0..20).all(|_| l.take("fill", "a")) && !l.take("fill", "a") && l.take("fill", "b"));
        assert!(*l.left("fill", "a", Instant::now() + Duration::from_secs(6)) > 1.9);
    }

    /// Plays the host and the extension.
    struct Ext(TcpStream);
    impl Ext {
        fn connect(dir: &Path, caller: &str) -> Option<Self> {
            let cfg = std::fs::read_to_string(dir.join("bridge.cfg")).unwrap();
            let get = |k: &str| cfg.lines().find_map(|l| l.strip_prefix(k)).unwrap().to_string();
            let (port, secret) = (get("port=").parse::<u16>().unwrap(), get("secret="));
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            let nh = random_hex(16);
            write_frame(&s, format!("DHVB1 H {nh} {}", B64.encode(caller)).as_bytes()).unwrap();
            let f = read_frame(&mut s, None)?;
            let p: Vec<&str> = std::str::from_utf8(&f).unwrap().split(' ').collect();
            assert_eq!(p[3], hex(&proof(&secret, "S", &nh, p[2]).finalize().into_bytes()));
            write_frame(&s, format!("DHVB1 C {}", hex(&proof(&secret, "C", &nh, p[2]).finalize().into_bytes())).as_bytes()).unwrap();
            let mut e = Self(s);
            assert_eq!(e.read()["type"], "bridge.ready");
            Some(e)
        }
        fn read(&mut self) -> Value {
            serde_json::from_slice(&read_frame(&mut self.0, Some(Instant::now() + Duration::from_secs(10))).unwrap()).unwrap()
        }
        fn ask(&mut self, v: Value) -> Value {
            write_frame(&self.0, v.to_string().as_bytes()).unwrap();
            self.read()
        }
    }

    /// `Bridge::look` when nobody else is using it.
    fn look(b: &Bridge) -> (bool, Vec<(Client, bool)>) {
        std::iter::repeat_with(|| { std::thread::yield_now(); b.look() }).flatten().next().unwrap()
    }
    #[test]
    fn a_browser_pairs_reads_and_saves() {
        let d = Dir::new("bridge");
        let path = d.0.join("vault.dhv");
        Vault::create(&path, "senha inventada 1").unwrap();
        let v = Arc::new(Mutex::new(Vault::new(path.clone())));
        let open = || { let o = open_file(&path, &With::Master("senha inventada 1".to_string().into())).unwrap(); lock(&v).enter(o).unwrap() };
        let yes = Arc::new(AtomicBool::new(false));
        let y = yes.clone();
        let b = Bridge::new(d.0.join("bridge"), v.clone(), Box::new(move |_, _| y.load(Relaxed)), Box::new(|| {}));
        b.start().unwrap();
        let dir = d.0.join("bridge");
        let ours = "chrome-extension://dpibeiimcolhiofphhncmjbejgcfblgh/";
        assert!(Ext::connect(&dir, "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/").is_none());
        let mut e = Ext::connect(&dir, ours).unwrap();
        assert_eq!(e.ask(json!({"id":1,"type":"status"})), json!({"id":1,"ok":true,"paired":false}));
        assert_eq!(e.ask(json!({"id":2,"type":"logins.query","url":"https://x.com"}))["error"], "not_paired");
        // refused, then accepted
        assert_eq!(e.ask(json!({"id":3,"type":"pair.request","clientName":"Teste"}))["pending"], true);
        assert_eq!(e.read()["error"], "rejected");
        yes.store(true, Relaxed);
        assert_eq!(e.ask(json!({"id":4,"type":"pair.request","clientName":"Teste"}))["pending"], true);
        let r = e.read();
        let (id, token) = (r["clientId"].clone(), r["token"].as_str().unwrap().to_string());
        assert_eq!(r["ok"], true);
        assert!(!std::fs::read_to_string(dir.join("pairings.json")).unwrap().contains(&token));
        assert_eq!(e.ask(json!({"id":5,"type":"logins.query","url":"https://x.com"}))["error"], "locked");
        open();
        assert_eq!(e.ask(json!({"id":6,"type":"logins.save","url":"https://www.x.com/a?b","username":" ana ","password":"p1"})), json!({"id":6,"ok":true,"saved":true,"updated":false}));
        assert_eq!(e.ask(json!({"id":7,"type":"logins.save","url":"https://www.x.com","username":"ana","password":"p1"}))["unchanged"], true);
        assert_eq!(e.ask(json!({"id":8,"type":"logins.save","url":"https://x.com","username":"ana","password":"p2"}))["updated"], true);
        assert_eq!(e.ask(json!({"id":9,"type":"logins.check","url":"https://x.com","username":"ana","password":"p1"})), json!({"id":9,"ok":true,"exists":true,"same":false}));
        let q = e.ask(json!({"id":10,"type":"logins.query","url":"https://mail.x.com","topUrl":"https://x.com"}));
        let l = &q["logins"][0];
        assert_eq!((&l["username"], &l["match"], &l["host"]), (&json!("ana"), &json!("domain"), &json!("www.x.com")));
        assert_eq!(e.ask(json!({"id":11,"type":"logins.query","url":"https://x.com","topUrl":"https://evil.com"}))["error"], "cross_site_frame");
        assert_eq!(e.ask(json!({"id":12,"type":"logins.fill","url":"https://x.com","entryId":l["entryId"]}))["password"], "p2");
        assert_eq!(e.ask(json!({"id":13,"type":"logins.fill","url":"https://y.com","entryId":l["entryId"]}))["error"], "not_found");
        assert_eq!(lock(&v).entries()[0].site, "https://www.x.com");
        // the token works on a new connection of the same extension only
        let mut f = Ext::connect(&dir, "C:\\x.json\nvault@darkhub.app").unwrap();
        assert_eq!(f.ask(json!({"id":1,"type":"auth","clientId":id,"token":token}))["error"], "auth_failed");
        let mut g = Ext::connect(&dir, ours).unwrap();
        assert_eq!(g.ask(json!({"id":1,"type":"auth","clientId":id,"token":token})), json!({"id":1,"ok":true,"unlocked":true}));
        assert_eq!(look(&b).1.len(), 1);
        b.revoke(id.as_str().unwrap()).unwrap();
        assert_eq!(g.read()["type"], "revoked");
        assert!(read_frame(&mut g.0, None).is_none() && look(&b).1.is_empty());
        b.stop();
        assert!(!dir.join("bridge.cfg").exists() && !look(&b).0);
    }

    #[test]
    fn a_question_is_given_up_when_the_extension_cancels() {
        let d = Dir::new("cancel");
        let v = Arc::new(Mutex::new(Vault::new(d.0.join("none"))));
        let wait: Asker = Box::new(|_, stop| { while !stop.load(Relaxed) { std::thread::sleep(Duration::from_millis(5)); } true });
        let b = Bridge::new(d.0.clone(), v, wait, Box::new(|| {}));
        b.start().unwrap();
        let mut e = Ext::connect(&d.0, "x\nvault@darkhub.app").unwrap();
        assert_eq!(e.ask(json!({"id":1,"type":"pair.request"}))["pending"], true);
        // the question is open: another one is refused and "cancel" is still heard
        assert_eq!(e.ask(json!({"id":2,"type":"pair.request"}))["error"], "busy");
        let (x, y) = (e.ask(json!({"id":3,"type":"pair.cancel"})), e.read());
        assert!([&x, &y].iter().any(|r| r["id"] == 3) && [&x, &y].iter().any(|r| r["error"] == "rejected"));
        b.stop();
    }

    #[test]
    fn registration_keeps_and_restores_what_was_there() {
        let d = Dir::new("reg");
        let name = format!(r"Software\DarkHubNativeTest{}", std::process::id());
        let root = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).create_subkey(&name).unwrap().0;
        let r = Registry { root, dir: d.0.join("b") };
        let host = d.0.join("host.exe");
        std::fs::write(&host, "MZ").unwrap();
        let other = d.0.join("electron.json").to_string_lossy().into_owned();
        std::fs::write(&other, "{}").unwrap();
        r.root.create_subkey(Registry::key("edge")).unwrap().0.set_value("", &other).unwrap();
        assert_eq!((r.status("chrome"), r.status("edge")), (Reg::No, Reg::Other));
        r.unregister("edge").unwrap();
        assert_eq!(r.value("edge").unwrap(), other);
        for b in ["chrome", "edge", "firefox"] {
            r.register(b, &host).unwrap();
            assert_eq!(r.status(b), Reg::Ours);
            let m: Value = serde_json::from_slice(&std::fs::read(r.manifest(b)).unwrap()).unwrap();
            assert!(Path::new(m["path"].as_str().unwrap()).exists() && m["name"] == HOST_NAME);
            r.unregister(b).unwrap();
        }
        assert_eq!((r.status("chrome"), r.value("edge").unwrap()), (Reg::No, other));
        winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).delete_subkey_all(&name).unwrap();
    }
}
