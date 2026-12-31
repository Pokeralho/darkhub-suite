//! Kakugan (kakugan.darkhub.ink): Steam hours and cards on a server. The same API as the site; the session is its cookie,
//! encrypted by Windows and never shown.
use crate::{Say, lock, notify, say};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use dh_core::i18n::{I18n, Lang};
use dh_core::theme::P;
use dh_core::ui;
use dh_core::{Cx, settings, sys};
use eframe::egui::{self, RichText, TextEdit, Ui};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SITE: &str = "https://kakugan.darkhub.ink";
const MAX_GAMES: usize = 32;

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    session: Option<String>,
    notify: bool,
    auto_pause: bool,
    /// Warnings already given.
    sent: Vec<String>,
    /// Paused by DarkHub because a game opened: resumed when it closes, also after a restart.
    paused_by_us: Vec<String>,
    imported: bool,
}
impl Default for Saved {
    fn default() -> Self {
        Self { session: None, notify: true, auto_pause: true, sent: vec![], paused_by_us: vec![], imported: false }
    }
}

#[derive(Clone, Default, Deserialize, Debug)]
#[serde(rename_all = "camelCase", default)]
struct Status {
    asf_online: bool,
}
#[derive(Clone, Default, Deserialize, Debug)]
#[serde(rename_all = "camelCase", default)]
struct Offer {
    id: String,
    name: String,
    price_cents: i64,
    summary: String,
    features: Vec<String>,
    highlight: bool,
}
#[derive(Clone, Default, Deserialize, Debug)]
#[serde(default)]
struct Me {
    name: String,
    email: String,
}
#[derive(Clone, Default, Deserialize, Debug)]
#[serde(default)]
struct Game {
    id: u64,
    name: String,
}
#[derive(Clone, Default, Deserialize, Debug)]
#[serde(rename_all = "camelCase", default)]
struct Farming {
    name: String,
    cards_remaining: i64,
}
#[derive(Clone, Default, Deserialize, Debug)]
#[serde(rename_all = "camelCase", default)]
struct Cards {
    farming: Vec<Farming>,
    games_left: i64,
    cards_left: i64,
}
#[derive(Clone, Default, Deserialize, Debug)]
#[serde(rename_all = "camelCase", default)]
struct Account {
    id: String,
    steam_login: String,
    nickname: Option<String>,
    avatar: Option<String>,
    state: String,
    playing_elsewhere: bool,
    games: Vec<u64>,
    farm_cards: bool,
    invisible: bool,
    cards: Option<Cards>,
}
impl Account {
    fn name(&self) -> &str {
        self.nickname.as_deref().filter(|n| !n.is_empty()).unwrap_or(&self.steam_login)
    }
    /// What Steam asked for, as the API calls it.
    fn need(&self) -> Option<&str> {
        self.state.strip_prefix("needs_").filter(|n| matches!(*n, "password" | "email_code" | "app_code"))
    }
}
#[derive(Clone, Default, Deserialize, Debug)]
#[serde(rename_all = "camelCase", default)]
struct Plan {
    id: String,
    name: String,
    kind: String,
    slots: usize,
    active: bool,
    expires_at: String,
    minutes_total: i64,
    minutes_used: i64,
    accounts: Vec<Account>,
}
#[derive(Clone, Default, Deserialize, Debug)]
#[serde(rename_all = "camelCase", default)]
struct Dash {
    asf_online: bool,
    plans: Vec<Plan>,
}
impl Dash {
    fn accounts(&self) -> impl Iterator<Item = &Account> {
        self.plans.iter().flat_map(|p| &p.accounts)
    }
}
#[derive(Clone, Default, Deserialize, Debug)]
#[serde(rename_all = "camelCase", default)]
struct Attempt {
    id: String,
    state: String,
    qr_url: Option<String>,
    error: Option<String>,
}

#[derive(Debug)]
struct Refused {
    /// 0: no answer.
    code: u16,
    say: Say,
}

/// `None`: nothing about the session. `Some(None)`: the server ended it.
fn session(cookies: &[&str]) -> Option<Option<String>> {
    cookies.iter().find_map(|c| {
        let mut parts = c.split(';').map(str::trim);
        let v = parts.next()?.strip_prefix("kg_sess=")?;
        let over = parts.any(|p| {
            let p = p.to_ascii_lowercase();
            p == "max-age=0" || p.strip_prefix("expires=").and_then(|d| chrono::DateTime::parse_from_rfc2822(d).ok()).is_some_and(|d| d < chrono::Utc::now())
        });
        Some((!v.is_empty() && !over).then(|| v.to_string()))
    })
}

struct State {
    d: Saved,
    /// As the cookie carries it.
    token: Option<String>,
    status: Option<Status>,
    offers: Vec<Offer>,
    me: Option<Me>,
    dash: Option<Dash>,
    names: BTreeMap<u64, String>,
    hits: Vec<Game>,
    msg: Option<Result<Say, Say>>,
    busy: usize,
    loaded: bool,
    /// The site ended the session: the sign-in form says why it is there.
    ended: bool,
    fresh: Option<Instant>,
    /// The QR sign-in on screen and its switch.
    qr: Option<(Attempt, Arc<AtomicBool>)>,
}

struct Kg {
    s: Mutex<State>,
    file: PathBuf,
    disk: Mutex<()>,
    site: String,
    a: ureq::Agent,
    wake: Box<dyn Fn() + Send + Sync>,
    /// The language of the page: some messages are kept as text.
    pt: AtomicBool,
    /// The file is there and another program keeps it: nothing is written over it.
    unread: bool,
}

type Res<T> = Result<T, Refused>;
fn held() -> Say {
    say!("Outro programa está usando o arquivo do Kakugan, com a sua conta. Para não apagar nada, o que mudar agora não fica salvo. Abra o DarkHub de novo.", "Another program is using the Kakugan file, which has your account. So that nothing is erased, what you change now is not saved. Open DarkHub again.")
}

/// Development builds may talk to a server of a test on this PC, and to nothing else.
fn server() -> String {
    std::env::var("DARKHUB_KAKUGAN").ok().filter(|u| cfg!(debug_assertions) && u.starts_with("http://127.0.0.1:")).unwrap_or(SITE.into())
}

impl Kg {
    fn open(file: PathBuf, electron: &Path, pt: bool, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (mut unread, mut msg) = (false, None);
        let again = || Saved { imported: true, ..Default::default() }; // an old sign-in does not come back over a newer one
        let mut d: Saved = match settings::read(&file) {
            Ok(None) => Saved::default(),
            Ok(Some(b)) => serde_json::from_slice(&b).unwrap_or_else(|_| {
                unread = std::fs::rename(&file, file.with_extension("damaged.json")).is_err(); // kept to be looked at
                msg = Some(Err(say!("Os ajustes do Kakugan estavam danificados e voltaram ao padrão. Entre de novo.", "The Kakugan settings were damaged and are back to the defaults. Sign in again.")));
                again()
            }),
            Err(_) => {
                unread = true;
                again()
            }
        };
        if unread {
            msg = Some(Err(held()));
        }
        if !d.imported {
            d.imported = true;
            if let Some(v) = std::fs::read(electron.join("kakugan-state.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
                d.notify = v["notify"] != false;
                d.auto_pause = v["autoPause"] != false;
            }
            d.session = std::fs::read(electron.join("kakugan-session.bin")).ok().and_then(|b| crate::ssh::safe_storage(electron, &b)).and_then(|s| {
                let s = percent_encoding::utf8_percent_encode(std::str::from_utf8(&s).ok()?, percent_encoding::NON_ALPHANUMERIC).to_string();
                Some(B64.encode(sys::protect(s.as_bytes()).ok()?))
            });
        }
        let token = d.session.as_ref().and_then(|s| String::from_utf8(sys::unprotect(&B64.decode(s).ok()?).ok()?).ok());
        let s = State { d, token, status: None, offers: vec![], me: None, dash: None, names: BTreeMap::new(), hits: vec![], msg, busy: 0, loaded: false, ended: false, fresh: None, qr: None };
        let site = server();
        let a = if site == SITE { crate::api(Duration::from_secs(20)) } else { ureq::Agent::config_builder().http_status_as_error(false).build().into() };
        Self { s: Mutex::new(s), file, disk: Mutex::new(()), site, a, wake: Box::new(wake), pt: AtomicBool::new(pt), unread }
    }
    /// Writes what there is now, whoever changed it. The window waits for the state on every frame, and not for the disk.
    fn save(&self) {
        if self.unread {
            lock(&self.s).msg = Some(Err(held()));
            return;
        }
        let _one = lock(&self.disk);
        let json = serde_json::to_vec_pretty(&lock(&self.s).d).expect("plain data");
        if let Err(e) = settings::write_atomic(&self.file, &json) {
            lock(&self.s).msg = Some(Err(say!("Não foi possível salvar: {}", "Could not save: {}", e)));
        }
    }
    fn keep(&self, token: Option<String>) {
        let mut s = lock(&self.s);
        s.d.session = token.as_ref().and_then(|t| Some(B64.encode(sys::protect(t.as_bytes()).ok()?)));
        s.ended = false;
        if token.is_none() {
            (s.me, s.dash) = (None, None);
        }
        s.token = token;
        drop(s);
        self.save();
    }

    fn ask<T: DeserializeOwned>(&self, method: &str, path: &str, body: Option<Value>) -> Res<T> {
        let signed = lock(&self.s).token.is_some();
        let mut b = ureq::http::Request::builder().method(method).uri(format!("{}{path}", self.site)).header("Accept", "application/json");
        if let Some(t) = &lock(&self.s).token {
            b = b.header("Cookie", format!("kg_sess={t}"));
        }
        let unread = |code, e: serde_json::Error| Refused { code, say: say!("O Kakugan deu uma resposta que não dá para ler: {}", "Kakugan gave an answer that cannot be read: {}", e) };
        let offline = |e: ureq::Error| {
            let e = crate::downloads::net(e);
            Refused { code: 0, say: Say::new(format!("Sem conexão com o Kakugan. {}", e.pt), format!("No connection to Kakugan. {}", e.en)) }
        };
        let r = match body {
            Some(v) => self.a.run(b.header("Content-Type", "application/json").body(v.to_string()).map_err(|e| Refused { code: 0, say: e.to_string().into() })?),
            None => self.a.run(b.body(()).map_err(|e| Refused { code: 0, say: e.to_string().into() })?),
        };
        let mut r = r.map_err(offline)?;
        let code = r.status().as_u16();
        let set: Vec<&str> = r.headers().get_all("set-cookie").iter().filter_map(|v| v.to_str().ok()).collect();
        if let Some(t) = session(&set) {
            self.keep(t);
        }
        let ok = (200..300).contains(&code);
        // an answer cut on the way is not an empty one: an empty `me` ends the session
        let text = r.body_mut().with_config().limit(4 << 20).read_to_string().or_else(|e| if ok { Err(offline(e)) } else { Ok(String::new()) })?;
        let v: Value = match serde_json::from_str(&text) {
            Err(e) if ok && !text.trim().is_empty() => return Err(unread(code, e)),
            r => r.unwrap_or_default(),
        };
        if !ok {
            if code == 401 {
                self.keep(None);
                lock(&self.s).ended = signed;
            }
            return Err(Refused { code, say: v["error"].as_str().map_or_else(|| say!("O Kakugan respondeu {}.", "Kakugan answered {}.", code), |e| e.to_string().into()) });
        }
        serde_json::from_value(v).map_err(|e| unread(code, e))
    }
    /// For answers that carry nothing of use.
    fn tell(&self, method: &str, path: &str, body: Option<Value>) -> Res<()> {
        self.ask::<Value>(method, path, body).map(drop)
    }

    fn dashboard(&self) -> Res<()> {
        let d: Dash = self.ask("GET", "/api/dashboard", None)?;
        let ids: Vec<String> = {
            let mut s = lock(&self.s);
            s.fresh = Some(Instant::now());
            let ids: HashSet<u64> = d.accounts().flat_map(|a| a.games.iter().copied()).filter(|g| !s.names.contains_key(g)).collect();
            s.dash = Some(d);
            ids.into_iter().take(64).map(|i| i.to_string()).collect()
        };
        if !ids.is_empty() {
            // without names the screen shows the numbers
            let g: Vec<Game> = self.ask("GET", &format!("/api/steam/apps?ids={}", ids.join(",")), None).unwrap_or_default();
            lock(&self.s).names.extend(g.into_iter().map(|g| (g.id, g.name)));
        }
        Ok(())
    }
    fn load(&self) -> Res<()> {
        let status = self.ask("GET", "/api/status", None)?;
        let offers = self.ask("GET", "/api/plans", None)?;
        {
            let mut s = lock(&self.s);
            (s.status, s.offers) = (Some(status), offers);
        }
        if lock(&self.s).token.is_some() {
            let me = match self.ask("GET", "/api/me", None) {
                Err(e) if e.code == 401 => return Ok(()), // the session ended: the sign-in form says it
                r => r?,
            };
            // for a session that it no longer knows the site says 200 and `null`
            let Some(me) = me else {
                self.keep(None);
                lock(&self.s).ended = true;
                return Ok(());
            };
            lock(&self.s).me = Some(me);
            self.dashboard()?;
        }
        Ok(())
    }

    /// Runs on a thread; the message, good or bad, shows on the screen.
    fn go(self: &Arc<Self>, f: impl FnOnce(&Self) -> Res<Option<Say>> + Send + 'static) {
        lock(&self.s).busy += 1;
        let me = self.clone();
        std::thread::spawn(move || {
            let r = f(&me);
            let mut s = lock(&me.s);
            s.busy -= 1;
            s.loaded = true;
            match r {
                Ok(m) => s.msg = m.map(Ok),
                Err(e) => s.msg = Some(Err(e.say)),
            }
            drop(s);
            (me.wake)();
        });
    }
    /// A change to an account and then how everything is now.
    fn change(self: &Arc<Self>, method: &'static str, path: String, body: Option<Value>, say: Option<Say>) {
        self.go(move |k| {
            k.tell(method, &path, body)?;
            k.dashboard()?;
            Ok(say)
        });
    }

    fn sign_out(self: &Arc<Self>) {
        self.go(|k| {
            // after this nobody here could turn them back on
            let back = k.resume();
            let r = k.tell("POST", "/api/auth/logout", Some(json!({})));
            k.keep(None); // this PC forgets it either way
            lock(&k.s).ended = false;
            r?;
            back.map(|()| None).map_err(|e| Refused { code: e.code, say: say!("Você saiu, mas uma conta pausada pelo jogo pode ter ficado parada. Confira no site.", "You signed out, but an account paused for the game may still be paused. Check on the website.") })
        });
    }
    /// How the accounts are now; what was said before stays when it was good news.
    fn again(self: &Arc<Self>, said: Option<Result<Say, Say>>) {
        self.go(move |k| {
            lock(&k.s).fresh = Some(Instant::now()); // a refusal also waits 30 s
            k.dashboard()?;
            Ok(said.and_then(Result::ok))
        });
    }
    fn prefs(self: &Arc<Self>, warn: bool, pause: bool) {
        let me = self.clone();
        std::thread::spawn(move || {
            let mut s = lock(&me.s);
            (s.d.notify, s.d.auto_pause) = (warn, pause);
            drop(s);
            me.save();
            (me.wake)();
        });
    }
    /// The same from outside the page, which may not have been drawn yet: the warnings stay as they are.
    fn pause_in_games(self: &Arc<Self>, on: bool) {
        let warn = lock(&self.s).d.notify;
        self.prefs(warn, on);
    }
    /// The name of a game that was just chosen.
    fn name(&self, g: Game) {
        lock(&self.s).names.insert(g.id, g.name);
    }
    fn forget_hits(&self) {
        lock(&self.s).hits.clear();
    }
    fn stop_sign_in(&self) {
        if let Some(q) = lock(&self.s).qr.take() {
            q.1.store(true, Relaxed);
        }
    }

    fn sign_in(self: &Arc<Self>, target: Value) {
        self.stop_sign_in(); // one that is still waiting would go on with no code on screen
        let stop = Arc::new(AtomicBool::new(false));
        lock(&self.s).qr = Some((Attempt::default(), stop.clone()));
        let me = self.clone();
        std::thread::spawn(move || {
            let mut id = String::new();
            let go = |id: &mut String| -> Res<bool> {
                let mut body = target;
                body["method"] = "qr".into();
                let mut a: Attempt = me.ask("POST", "/api/steam-login", Some(body))?;
                *id = a.id.clone();
                loop {
                    let over = a.state == "done" || a.state == "failed";
                    if let Some(q) = mine(&mut lock(&me.s), &stop) {
                        *q = a.clone();
                    }
                    (me.wake)();
                    if over {
                        id.clear(); // nothing left to cancel
                        return Ok(a.state == "done");
                    }
                    for _ in 0..20 {
                        if stop.load(Relaxed) {
                            return Ok(false);
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    a = me.ask("GET", &format!("/api/steam-login/{}", enc(id)), None)?;
                }
            };
            let r = go(&mut id);
            if !id.is_empty() {
                _ = me.tell("DELETE", &format!("/api/steam-login/{}", enc(&id)), None); // the site ends it by itself after a while
            }
            match r {
                Ok(true) => {
                    lock(&me.s).qr.take_if(|q| Arc::ptr_eq(&q.1, &stop));
                    me.go(|k| k.dashboard().map(|()| Some(say!("Conta Steam conectada. Ela começa a farmar em alguns segundos.", "Steam account connected. It starts farming in a few seconds."))));
                }
                Ok(false) => {}
                Err(e) => {
                    if let Some(q) = mine(&mut lock(&me.s), &stop) {
                        q.error = Some(if me.pt.load(Relaxed) { e.say.pt } else { e.say.en });
                        q.state = "failed".into();
                    }
                }
            }
            (me.wake)();
        });
    }

    /// Every 5 minutes, warnings; every 10 seconds, whether a game of the Library is open.
    fn watch(&self) {
        let mut last: Option<Dash> = None;
        // this game was dealt with: an account the user turns back on in the middle of it stays on
        let mut held = false;
        for turn in 0u64.. {
            std::thread::sleep(Duration::from_secs(10));
            let (on, warn, pause, paused) = {
                let s = lock(&self.s);
                (s.token.is_some(), s.d.notify, s.d.auto_pause, !s.d.paused_by_us.is_empty())
            };
            if !on {
                (last, held) = (None, false);
                continue;
            }
            // `paused` stays: turning the option off, or closing DarkHub during a game, still resumes
            let playing = (pause || paused) && library_game_open(&settings::data_dir().join("library.json"));
            // no answer now: the next turn tries again
            if playing && pause && !held {
                held = self.pause().is_ok();
            } else if !playing {
                held = false;
                if paused {
                    _ = self.resume();
                }
            }
            if warn && turn % 30 == 3 {
                let r = self.dashboard();
                if r.as_ref().is_err_and(|e| e.code == 401) {
                    notify(self.say(&say!("Kakugan: entre de novo", "Kakugan: sign in again")), self.say(&say!("Sua sessão terminou. Abra o DarkHub para voltar a receber avisos e pausar o farm nos jogos.", "Your session ended. Open DarkHub to get warnings and pause the farm during games again.")));
                    (self.wake)();
                }
                let (Ok(()), Some(d)) = (r, lock(&self.s).dash.clone()) else { continue };
                forget(&mut lock(&self.s).d.sent, &d);
                let new = alerts(last.as_ref(), &d, &lock(&self.s).d.sent, chrono::Utc::now().timestamp_millis());
                for (_, title, body) in &new {
                    notify(self.say(title), self.say(body));
                }
                if !new.is_empty() {
                    let mut s = lock(&self.s);
                    s.d.sent.extend(new.into_iter().map(|a| a.0));
                    let extra = s.d.sent.len().saturating_sub(300);
                    s.d.sent.drain(..extra);
                    drop(s);
                    self.save();
                }
                last = Some(d);
                (self.wake)();
            }
        }
    }
    fn say<'a>(&self, s: &'a Say) -> &'a str {
        if self.pt.load(Relaxed) { &s.pt } else { &s.en }
    }
    /// Every account is tried; an error means that one is still farming and it is worth trying again.
    fn pause(&self) -> Res<()> {
        self.dashboard()?;
        let ids: Vec<String> = lock(&self.s).dash.iter().flat_map(|d| &d.plans).filter(|p| p.active).flat_map(|p| &p.accounts).filter(|a| ["online", "connecting"].contains(&a.state.as_str())).map(|a| a.id.clone()).collect();
        let mut r = Ok(());
        for id in ids {
            {
                // written before the change: whatever happens next, it is resumed
                let mut s = lock(&self.s);
                if !s.d.paused_by_us.contains(&id) {
                    s.d.paused_by_us.push(id.clone());
                    drop(s);
                    self.save();
                }
            }
            if let Err(e) = self.tell("PATCH", &format!("/api/accounts/{}", enc(&id)), Some(json!({ "paused": true }))) {
                r = Err(e);
            }
        }
        r
    }
    fn resume(&self) -> Res<()> {
        let ours = lock(&self.s).d.paused_by_us.clone(); // in the `for` itself, the lock would last the whole loop
        for id in ours {
            match self.tell("PATCH", &format!("/api/accounts/{}", enc(&id)), Some(json!({ "paused": false }))) {
                Err(e) if e.code != 404 => return Err(e), // an account removed meanwhile has nothing to resume
                _ => {}
            }
            lock(&self.s).d.paused_by_us.retain(|x| *x != id);
            self.save();
        }
        Ok(())
    }
}
/// The code on screen, if it still is the one of this attempt: it may have been closed and another asked for.
fn mine<'a>(s: &'a mut State, stop: &Arc<AtomicBool>) -> Option<&'a mut Attempt> {
    s.qr.as_mut().filter(|q| Arc::ptr_eq(&q.1, stop)).map(|q| &mut q.0)
}
fn enc(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}

/// Is a program of the DarkHub Library running? The file belongs to the Library page and is only read.
fn library_game_open(file: &Path) -> bool {
    fn walk(v: &Value, out: &mut HashSet<String>) {
        match v {
            Value::Object(o) => o.iter().for_each(|(k, v)| match v.as_str() {
                Some(p) if matches!(k.as_str(), "exePath" | "exe_path") && !p.is_empty() => _ = out.insert(p.to_lowercase()),
                _ => walk(v, out),
            }),
            Value::Array(a) => a.iter().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    let mut games = HashSet::new();
    if let Some(v) = std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
        walk(&v, &mut games);
    }
    !games.is_empty() && running().iter().any(|p| games.contains(p))
}
/// Full path of every program this user can see, in lower case.
fn running() -> Vec<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::{ProcessStatus::EnumProcesses, Threading::*};
    let mut ids = vec![0u32; 8192];
    let mut n = 0;
    unsafe {
        if EnumProcesses(ids.as_mut_ptr(), size_of_val(&ids[..]) as u32, &mut n).is_err() {
            return vec![];
        }
        ids[..n as usize / 4].iter().filter_map(|id| {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, *id).ok()?;
            let (mut b, mut l) = ([0u16; 1024], 1024);
            let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(b.as_mut_ptr()), &mut l);
            _ = CloseHandle(h);
            r.ok().map(|()| String::from_utf16_lossy(&b[..l as usize]).to_lowercase())
        }).collect()
    }
}

/// The key of "this account stopped"; it lasts for as long as the account waits for the user.
fn stopped(a: &Account) -> String {
    format!("input:{}:{}", a.id, a.state)
}
/// An account that went back to work may warn again the next time it stops.
fn forget(sent: &mut Vec<String>, d: &Dash) {
    let still: HashSet<String> = d.accounts().map(stopped).collect();
    sent.retain(|k| !k.starts_with("input:") || still.contains(k));
}

/// What deserves a notification, compared with the last look. `sent` keeps the same warning from coming twice.
fn alerts(prev: Option<&Dash>, d: &Dash, sent: &[String], now: i64) -> Vec<(String, Say, Say)> {
    const DAY: i64 = 86_400_000;
    let mut out = vec![];
    if prev.is_some_and(|p| p.asf_online != d.asf_online) {
        out.push(if d.asf_online {
            (format!("asf:on:{now}"), say!("Kakugan: farm de volta", "Kakugan: farm is back"), say!("O servidor voltou e as contas voltaram a farmar.", "The server is back and the accounts are farming again."))
        } else {
            (format!("asf:off:{now}"), say!("Kakugan: farm fora do ar", "Kakugan: farm offline"), say!("O servidor caiu; as horas param até ele voltar.", "The server is down; hours stop until it is back."))
        });
    }
    let mut once = |key: String, a: Say, b: Say| {
        if !sent.contains(&key) {
            out.push((key, a, b));
        }
    };
    for p in &d.plans {
        let left = chrono::DateTime::parse_from_rfc3339(&p.expires_at).map_or(0, |e| e.timestamp_millis() - now);
        if p.active && left > 0 && left <= 3 * DAY {
            // the date is in the key: a renewed plan warns again near its new end
            once(format!("expire:{}:{}", p.id, p.expires_at), say!("Kakugan: {} vence em {} dia(s)", "Kakugan: {} ends in {} day(s)", p.name, (left + DAY - 1) / DAY), say!("Renove no site para as contas continuarem farmando.", "Renew on the website to keep the accounts farming."));
        }
        if p.kind == "HOURS" && p.minutes_total > 0 {
            let h = (p.minutes_total - p.minutes_used) / 60;
            if p.minutes_used >= p.minutes_total {
                once(format!("hours:{}:{}", p.id, p.minutes_total), say!("Kakugan: as horas acabaram", "Kakugan: no hours left"), say!("O plano {} usou todas as horas. Compre mais no site.", "The plan {} used every hour. Buy more on the website.", p.name));
            } else if h <= 10 {
                once(format!("hourslow:{}:{}", p.id, p.minutes_total), say!("Kakugan: faltam {} horas", "Kakugan: {} hours left", h), say!("O plano {} está quase no fim.", "The plan {} is almost over.", p.name));
            }
        }
        for a in &p.accounts {
            let why = match a.state.as_str() {
                "needs_password" => say!("A Steam pediu a senha.", "Steam asked for the password."),
                "needs_email_code" => say!("A Steam pediu o código do e-mail.", "Steam asked for the e-mail code."),
                "needs_app_code" => say!("A Steam pediu o código do Steam Guard.", "Steam asked for the Steam Guard code."),
                "missing" => say!("Precisa entrar na Steam de novo (QR Code).", "It must sign in to Steam again (QR code)."),
                _ => continue,
            };
            {
                once(stopped(a), say!("Kakugan: {} parou", "Kakugan: {} stopped", a.name()), Say::new(format!("{} Abra o DarkHub para continuar.", why.pt), format!("{} Open DarkHub to continue.", why.en)));
            }
        }
    }
    out
}

#[path = "kakugan_page.rs"]
mod page;
pub use page::Page;

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, Read, Write};

    #[test]
    fn cookies() {
        assert_eq!(session(&["a=b", "kg_sess=x%3Dy; Path=/; HttpOnly"]), Some(Some("x%3Dy".into())));
        assert_eq!(session(&["kg_sess=x; Expires=Thu, 01 Jan 1970 00:00:00 GMT"]), Some(None));
        assert_eq!((session(&["kg_sess=; Path=/"]), session(&["other=1"]), session(&["kg_sess=x; Max-Age=0"])), (Some(None), None, Some(None)));
    }

    /// The account and what DarkHub paused are in there: a file that another program holds is not replaced.
    #[test]
    fn a_file_that_cannot_be_read_is_not_replaced() {
        use std::os::windows::fs::OpenOptionsExt;
        let f = std::env::temp_dir().join(format!("dh-kg-held-{}.json", std::process::id()));
        let was = r#"{"session":"x","notify":false,"paused_by_us":["a"],"imported":true}"#;
        std::fs::write(&f, was).unwrap();
        let open = || Kg::open(f.clone(), std::path::Path::new("none"), true, || {});
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&f).unwrap();
        let k = open();
        drop(held);
        assert!(k.unread && matches!(lock(&k.s).msg, Some(Err(_))));
        k.keep(None);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), was);
        let k = open();
        assert!(!k.unread && lock(&k.s).d.paused_by_us == ["a"]);
        // a damaged one is kept aside
        std::fs::write(&f, "{broken").unwrap();
        let k = open();
        let kept = f.with_extension("damaged.json");
        assert!(!k.unread && matches!(lock(&k.s).msg, Some(Err(_))) && std::fs::read(&kept).unwrap() == b"{broken");
        std::fs::remove_file(kept).unwrap();
    }

    #[test]
    fn warnings_come_once() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-01-10T00:00:00Z").unwrap().timestamp_millis();
        let d: Dash = serde_json::from_value(json!({ "asfOnline": true, "plans": [
            { "id": "p", "name": "Horas", "kind": "HOURS", "active": true, "expiresAt": "2026-01-12T01:00:00Z", "minutesTotal": 6000, "minutesUsed": 5700, "accounts": [{ "id": "a", "steamLogin": "eu", "nickname": null, "state": "needs_app_code" }] },
        ] })).unwrap();
        let a = alerts(None, &d, &[], now);
        let titles: Vec<&str> = a.iter().map(|x| x.1.pt.as_str()).collect();
        assert_eq!(titles, ["Kakugan: Horas vence em 3 dia(s)", "Kakugan: faltam 5 horas", "Kakugan: eu parou"]);
        let sent: Vec<String> = a.into_iter().map(|x| x.0).collect();
        assert!(alerts(Some(&d), &d, &sent, now + 1).is_empty() && alerts(None, &d, &sent, now + 1).is_empty(), "nor when the app opens again");
        // it went back to work: the next stop warns again
        let mut works = d.clone();
        works.plans[0].accounts[0].state = "online".into();
        let mut kept = sent.clone();
        forget(&mut kept, &d);
        assert_eq!(kept, sent);
        forget(&mut kept, &works);
        assert_eq!(alerts(None, &d, &kept, now + 1).len(), 1);
        let down = Dash { asf_online: false, ..d.clone() };
        assert_eq!(alerts(Some(&d), &down, &sent, now)[0].1.en, "Kakugan: farm offline");
        assert_eq!(page::price(1290), "R$ 12,90");
    }

    fn until(f: impl Fn() -> bool) {
        assert!((0..400).any(|_| f() || { std::thread::sleep(Duration::from_millis(10)); false }), "it did not happen");
    }
    fn a_pause(b: &[u8]) -> bool {
        b.ends_with(b"true}")
    }
    /// Answers requests: the first line, the body, and whether the session came with it.
    fn serve(l: std::net::TcpListener, answer: impl Fn(&str, &[u8], bool) -> (u16, &'static str, Value) + Send + Sync + 'static) {
        let answer = Arc::new(answer);
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let answer = answer.clone();
                std::thread::spawn(move || {
                    let mut w = c.try_clone().unwrap();
                    let mut r = std::io::BufReader::new(c);
                    loop {
                        let mut head = String::new();
                        while !head.ends_with("\r\n\r\n") {
                            if r.read_line(&mut head).unwrap_or(0) == 0 {
                                break;
                            }
                        }
                        if head.is_empty() {
                            break;
                        }
                        let low = head.to_lowercase();
                        let n = low.lines().find_map(|l| l.strip_prefix("content-length: ")).map_or(0, |n| n.trim().parse().unwrap());
                        let mut b = vec![0; n];
                        r.read_exact(&mut b).unwrap();
                        let first = head.lines().next().unwrap().replace(" HTTP/1.1", "");
                        let (code, extra, a) = answer(&first, &b, low.contains("cookie: kg_sess=tok"));
                        let a = a.to_string();
                        if write!(w, "HTTP/1.1 {code} x\r\n{extra}Content-Length: {}\r\n\r\n{a}", a.len()).is_err() {
                            break;
                        }
                    }
                });
            }
        });
    }
    /// A pretend service to look at the signed-in screen with, and the settings that lead to it: `DH_FILE=<kakugan.json>`,
    /// then `DARKHUB_KAKUGAN=http://127.0.0.1:18437 DarkHub --shot kakugan`. It stays for `DH_SECS`.
    #[test]
    #[ignore]
    fn a_service_for_pictures() {
        let file = std::env::var_os("DH_FILE").expect("where the settings go");
        let l = std::net::TcpListener::bind("127.0.0.1:18437").unwrap();
        let end = |days: i64| (chrono::Utc::now() + chrono::Duration::days(days)).to_rfc3339();
        let (soon, late) = (end(6), end(27));
        let games = json!([{ "id": 730, "name": "Counter-Strike 2" }, { "id": 570, "name": "Dota 2" }, { "id": 1245620, "name": "ELDEN RING" }, { "id": 413150, "name": "Stardew Valley" }, { "id": 105600, "name": "Terraria" }, { "id": 292030, "name": "The Witcher 3: Wild Hunt" }, { "id": 367520, "name": "Hollow Knight" }]);
        serve(l, move |first, _, _| (200, "", match first {
            "GET /api/status" => json!({ "asfOnline": true }),
            "GET /api/me" => json!({ "name": "Eu", "email": "eu@example.org" }),
            "GET /api/plans" => json!([]),
            "GET /api/dashboard" => json!({ "asfOnline": true, "plans": [
                { "id": "p", "name": "Ilimitado", "kind": "UNLIMITED", "slots": 4, "active": true, "expiresAt": late, "accounts": [
                    { "id": "a", "steamLogin": "conta_principal", "nickname": "Principal", "state": "online", "games": [730, 570, 1245620, 413150, 105600, 292030, 367520], "farmCards": true, "cards": { "farming": [{ "name": "Hollow Knight", "cardsRemaining": 3 }], "gamesLeft": 9, "cardsLeft": 31 } },
                    { "id": "b", "steamLogin": "segunda", "state": "needs_app_code", "games": [570], "invisible": true },
                    { "id": "c", "steamLogin": "terceira", "state": "paused", "games": [] },
                ] },
                { "id": "h", "name": "Pacote de horas", "kind": "HOURS", "slots": 1, "active": true, "expiresAt": soon, "minutesTotal": 6000, "minutesUsed": 5100, "accounts": [{ "id": "d", "steamLogin": "dos_cartoes", "state": "missing", "games": [105600] }] },
            ] }),
            f if f.starts_with("GET /api/steam/") => games.clone(),
            _ => json!({ "ok": true }),
        }));
        let s = Saved { session: Some(B64.encode(sys::protect(b"tok").unwrap())), imported: true, ..Default::default() };
        std::fs::write(&file, serde_json::to_vec(&s).unwrap()).unwrap();
        std::thread::sleep(Duration::from_secs(std::env::var("DH_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(100)));
        _ = std::fs::remove_file(file);
    }
    /// Nothing goes to the real site: a server inside the test answers.
    #[test]
    fn session_and_pause() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let log: Arc<Mutex<Vec<String>>> = Default::default();
        let seen = log.clone();
        serve(l, move |first, b, signed| {
            lock(&seen).push(format!("{first} {}{}", String::from_utf8_lossy(b), if signed { " signed" } else { "" }));
            match first {
                "POST /api/auth/login" => (200, "Set-Cookie: kg_sess=tok; Path=/; HttpOnly\r\n", json!({ "id": "1", "name": "Eu", "email": "a@b" })),
                "GET /api/dashboard" => (200, "", json!({ "asfOnline": true, "plans": [{ "id": "p", "active": true, "accounts": [{ "id": "bad", "state": "online" }, { "id": "a/1", "state": "online" }, { "id": "b", "state": "paused" }] }] })),
                // one account refuses: the others are still paused
                "PATCH /api/accounts/bad" if a_pause(b) => (500, "", json!({})),
                "GET /api/me" => (401, "", json!({ "error": "sessão vencida" })),
                _ => (200, "", json!({ "ok": true })),
            }
        });
        let dir = std::env::temp_dir().join(format!("dh-kg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let open = || {
            let mut k = Kg::open(dir.join("kakugan.json"), &dir.join("none"), true, || {});
            k.site = format!("http://127.0.0.1:{port}");
            k.a = ureq::Agent::config_builder().http_status_as_error(false).build().into();
            k
        };
        let k = open();
        let me: Me = k.ask("POST", "/api/auth/login", Some(json!({ "email": "a@b", "password": "x" }))).unwrap();
        assert_eq!(me.name, "Eu");
        assert!(!std::fs::read_to_string(dir.join("kakugan.json")).unwrap().contains("tok\""));
        assert_eq!(k.pause().unwrap_err().code, 500);
        assert_eq!(lock(&log).last().unwrap(), r#"PATCH /api/accounts/a%2F1 {"paused":true} signed"#);
        // closed in the middle of the game: the next start knows what to resume
        let k = open();
        assert_eq!(lock(&k.s).d.paused_by_us, ["bad", "a/1"]);
        assert!(k.pause().is_err() && lock(&k.s).d.paused_by_us.len() == 2, "tried again, written once");
        k.resume().unwrap();
        assert_eq!(lock(&log).last().unwrap(), r#"PATCH /api/accounts/a%2F1 {"paused":false} signed"#);
        assert!(lock(&k.s).d.paused_by_us.is_empty());
        let e = k.ask::<Me>("GET", "/api/me", None).unwrap_err();
        assert_eq!((e.code, e.say.pt.as_str()), (401, "sessão vencida"));
        assert!(lock(&k.s).token.is_none() && lock(&open().s).token.is_none(), "an ended session is forgotten");
        assert!(lock(&k.s).ended, "and the form says so");
        // the real site answers 200 and `null` for a session that ended; another strange answer is not that
        for (say, gone) in [("null", true), ("?", false)] {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let mut k = open();
            k.site = format!("http://{}", l.local_addr().unwrap());
            k.keep(Some("tok".into()));
            serve(l, move |first, _, _| (200, "", match first {
                "GET /api/me" if say == "null" => Value::Null,
                "GET /api/me" => json!(say),
                "GET /api/plans" => json!([]),
                _ => json!({}),
            }));
            assert_eq!(k.load().is_ok(), gone, "{say}");
            let s = lock(&k.s);
            assert_eq!((s.token.is_none(), s.ended), (gone, gone), "{say}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A disk that takes its time does not hold the window, and what is written is what there is at the end.
    #[test]
    fn the_window_does_not_wait_for_the_disk() {
        let f = std::env::temp_dir().join(format!("dh-kg-slow-{}.json", std::process::id()));
        let k = Arc::new(Kg::open(f.clone(), Path::new("none"), true, || {}));
        let slow = lock(&k.disk);
        k.prefs(false, false);
        until(|| k.s.try_lock().is_ok_and(|s| !s.d.auto_pause)); // the change is there and nobody holds the state
        std::thread::sleep(Duration::from_millis(50));
        assert!(k.s.try_lock().is_ok() && !f.exists());
        drop(slow);
        until(|| std::fs::read_to_string(&f).is_ok_and(|s| s.contains(r#""auto_pause": false"#)));
        drop(lock(&k.disk));
        std::fs::remove_file(f).unwrap();
    }

    /// The code was closed and another asked for: what comes late from the first is not shown over the second.
    #[test]
    fn a_late_answer_does_not_touch_the_new_code() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut k = Kg::open(std::env::temp_dir().join(format!("dh-kg-none-{}.json", std::process::id())), Path::new("none"), true, || {});
        k.site = format!("http://{}", l.local_addr().unwrap());
        k.a = ureq::Agent::config_builder().http_status_as_error(false).build().into();
        let k = Arc::new(k);
        let (first, over) = (Arc::new(AtomicBool::new(true)), Arc::new(AtomicBool::new(false)));
        let done = over.clone();
        serve(l, move |line, _, _| {
            if line == "POST /api/steam-login" && first.swap(false, Relaxed) {
                std::thread::sleep(Duration::from_millis(400));
                done.store(true, Relaxed);
                return (500, "", json!({ "error": "the first failed" }));
            }
            (200, "", json!({ "id": "2", "state": "waiting", "qrUrl": "https://example.org/2" }))
        });
        k.sign_in(json!({}));
        std::thread::sleep(Duration::from_millis(100));
        k.sign_in(json!({}));
        until(|| over.load(Relaxed) && lock(&k.s).qr.as_ref().is_some_and(|q| q.0.id == "2"));
        std::thread::sleep(Duration::from_millis(200));
        let s = lock(&k.s);
        let q = &s.qr.as_ref().unwrap().0;
        assert_eq!((q.state.as_str(), &q.error), ("waiting", &None));
        drop(s);
        k.stop_sign_in();
    }

    #[test]
    fn games_that_are_open() {
        let f = std::env::temp_dir().join(format!("dh-kg-lib-{}.json", std::process::id()));
        let me = std::env::current_exe().unwrap();
        std::fs::write(&f, json!({ "games": [{ "exePath": "C:\\none.exe" }] }).to_string()).unwrap();
        assert!(!library_game_open(&f));
        std::fs::write(&f, json!({ "games": [{ "exePath": me }] }).to_string()).unwrap();
        assert!(library_game_open(&f));
        std::fs::remove_file(f).unwrap();
        assert!(!library_game_open(Path::new("none")));
    }
}
