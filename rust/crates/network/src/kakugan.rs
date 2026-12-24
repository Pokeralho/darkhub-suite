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
    site: String,
    a: ureq::Agent,
    wake: Box<dyn Fn() + Send + Sync>,
    pt: bool,
}

type Res<T> = Result<T, Refused>;

impl Kg {
    fn open(file: PathBuf, electron: &Path, pt: bool, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let mut d: Saved = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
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
        let s = State { d, token, status: None, offers: vec![], me: None, dash: None, names: BTreeMap::new(), hits: vec![], msg: None, busy: 0, loaded: false, ended: false, fresh: None, qr: None };
        Self { s: Mutex::new(s), file, site: SITE.into(), a: crate::api(Duration::from_secs(20)), wake: Box::new(wake), pt }
    }
    fn save(&self, s: &mut State) {
        if let Err(e) = settings::write_atomic(&self.file, &serde_json::to_vec_pretty(&s.d).expect("plain data")) {
            s.msg = Some(Err(say!("Não foi possível salvar: {}", "Could not save: {}", e)));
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
        self.save(&mut s);
    }

    fn ask<T: DeserializeOwned>(&self, method: &str, path: &str, body: Option<Value>) -> Res<T> {
        let signed = lock(&self.s).token.is_some();
        let mut b = ureq::http::Request::builder().method(method).uri(format!("{}{path}", self.site)).header("Accept", "application/json");
        if let Some(t) = &lock(&self.s).token {
            b = b.header("Cookie", format!("kg_sess={t}"));
        }
        let offline = |_| Refused { code: 0, say: say!("Sem conexão com o Kakugan. Confira a internet e tente de novo.", "No connection to Kakugan. Check the internet and try again.") };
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
        let v: Value = r.body_mut().with_config().limit(4 << 20).read_json().unwrap_or_default();
        if !(200..300).contains(&code) {
            if code == 401 {
                self.keep(None);
                lock(&self.s).ended = signed;
            }
            return Err(Refused { code, say: v["error"].as_str().map_or_else(|| say!("O Kakugan respondeu {}.", "Kakugan answered {}.", code), |e| e.to_string().into()) });
        }
        serde_json::from_value(v).map_err(|e| Refused { code, say: say!("O Kakugan deu uma resposta que não dá para ler: {}", "Kakugan gave an answer that cannot be read: {}", e) })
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

    fn sign_in(self: &Arc<Self>, target: Value) {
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
                    if let Some(q) = &mut lock(&me.s).qr
                        && Arc::ptr_eq(&q.1, &stop)
                    {
                        q.0 = a.clone();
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
                    lock(&me.s).qr = None;
                    me.go(|k| k.dashboard().map(|()| Some(say!("Conta Steam conectada. Ela começa a farmar em alguns segundos.", "Steam account connected. It starts farming in a few seconds."))));
                }
                Ok(false) => {}
                Err(e) => {
                    if let Some(q) = &mut lock(&me.s).qr {
                        q.0.error = Some(if me.pt { e.say.pt } else { e.say.en });
                        q.0.state = "failed".into();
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
                    self.save(&mut s);
                }
                last = Some(d);
                (self.wake)();
            }
        }
    }
    fn say<'a>(&self, s: &'a Say) -> &'a str {
        if self.pt { &s.pt } else { &s.en }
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
                    self.save(&mut s);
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
            let mut s = lock(&self.s);
            s.d.paused_by_us.retain(|x| *x != id);
            self.save(&mut s);
        }
        Ok(())
    }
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

#[derive(Default)]
pub struct Page {
    k: Option<Arc<Kg>>,
    login: (String, String),
    codes: BTreeMap<String, String>,
    /// Account, its games, and the search.
    edit: Option<(String, Vec<u64>, String)>,
    /// The list was sent: it closes when the site accepts it.
    saving: bool,
    typed: Option<Instant>,
    remove: Option<Account>,
    pics: crate::picture::Pictures,
}

fn date(s: &str, lang: Lang) -> String {
    chrono::DateTime::parse_from_rfc3339(s).map_or("--".into(), |d| d.with_timezone(&chrono::Local).format(if lang == Lang::Pt { "%d/%m/%Y" } else { "%Y-%m-%d" }).to_string())
}
fn price(cents: i64) -> String {
    format!("R$ {},{:02}", cents / 100, cents % 100)
}
/// Payment, account creation and terms stay on the website.
fn site(path: &str) {
    sys::open_url(&format!("{SITE}{path}"));
}

impl Page {
    fn account(&mut self, ui: &mut Ui, t: &I18n, k: &Arc<Kg>, p: &Plan, a: &Account, names: &BTreeMap<u64, String>, hits: &[Game], idle: bool) {
        let path = format!("/api/accounts/{}", enc(&a.id));
        let game = |id: &u64| names.get(id).cloned().unwrap_or(format!("App {id}"));
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            self.pics.show(ui, a.avatar.clone().filter(|u| u.starts_with("https://")).map(crate::picture::From::Web), 36.0, "Gamepad2");
            ui.label(RichText::new(a.name()).color(P.strong));
            if a.name() != a.steam_login {
                ui.label(RichText::new(&a.steam_login).color(P.muted));
            }
            let key = format!("kg.state.{}", a.state);
            let text = t.t(&key);
            ui.label(RichText::new(if text == key { &a.state } else { text }).color(match a.state.as_str() {
                "online" => P.ok,
                "connecting" | "paused" | "stopped" => P.muted,
                _ => P.warn,
            }));
            if a.playing_elsewhere {
                ui.label(RichText::new(t.t("kg.playingElsewhere")).color(P.muted));
            }
        });
        ui.horizontal_wrapped(|ui| {
            let flip = |field: &str, v: bool| k.change("PATCH", path.clone(), Some(json!({ field: v })), None);
            let paused = a.state == "paused";
            if ui::button(ui, t.t(if paused { "kg.resume" } else { "kg.pause" }), idle && p.active).clicked() {
                flip("paused", !paused);
            }
            let mut on = a.invisible;
            if ui.add_enabled(idle, dh_core::ui::Check::new(&mut on, t.t("kg.invisible"))).on_hover_text(t.t("kg.invisibleHelp")).changed() {
                flip("invisible", on);
            }
            if p.kind == "UNLIMITED" {
                let mut on = a.farm_cards;
                if ui.add_enabled(idle, dh_core::ui::Check::new(&mut on, t.tx("Cartas", "Cards"))).changed() {
                    flip("farmCards", on);
                }
            }
            if p.kind != "CARDS" && ui::button(ui, &format!("{} ({})", t.t("kg.games"), a.games.len()), true).clicked() {
                self.edit = if self.edit.as_ref().is_some_and(|e| e.0 == a.id) { None } else { Some((a.id.clone(), a.games.clone(), String::new())) };
                self.saving = false;
                lock(&k.s).hits.clear();
            }
            if (a.need().is_some() || matches!(a.state.as_str(), "missing" | "stopped")) && ui::button(ui, t.t("kg.relogin"), p.active).clicked() {
                k.sign_in(json!({ "accountId": a.id }));
            }
            if ui::button(ui, t.t("kg.remove"), idle).clicked() {
                self.remove = Some(a.clone());
            }
        });
        if let Some(need) = a.need() {
            let v = self.codes.entry(a.id.clone()).or_default();
            ui.horizontal(|ui| {
                let l = ui.label(RichText::new(t.t(&format!("kg.need.{need}"))).color(P.warn));
                ui.add(TextEdit::singleline(v).password(need == "password").char_limit(if need == "password" { 128 } else { 5 }).desired_width(160.0)).labelled_by(l.id);
                if ui::button(ui, t.t("kg.send"), idle && !v.is_empty()).clicked() {
                    let body = json!({ "kind": need, "value": std::mem::take(v) });
                    k.change("POST", format!("{path}/login"), Some(body), Some(t.t("kg.inputSent").to_string().into()));
                }
            });
        }
        if let Some(c) = a.cards.as_ref().filter(|c| !c.farming.is_empty()) {
            let l: Vec<String> = c.farming.iter().map(|g| format!("{} ({})", g.name, g.cards_remaining)).collect();
            ui::help(ui, &format!("{}: {}. {} {} {} {}", t.t("kg.cardsFarming"), l.join(", "), c.cards_left, t.t("kg.cardsLeft"), c.games_left, t.t("kg.gamesWord")));
        }
        if self.saving && idle && self.edit.as_ref().is_some_and(|e| e.0 == a.id) {
            self.saving = false;
            if !matches!(lock(&k.s).msg, Some(Err(_))) {
                self.edit = None;
            }
        }
        let Some((_, list, q)) = self.edit.as_mut().filter(|e| e.0 == a.id) else {
            if !a.games.is_empty() {
                ui::help(ui, &format!("{}: {}", t.t("kg.hoursIn"), a.games.iter().map(game).collect::<Vec<_>>().join(", ")));
            }
            return;
        };
        ui.horizontal_wrapped(|ui| {
            let mut out = None;
            for g in list.iter() {
                if ui.button(format!("{}  ×", game(g))).on_hover_text(t.t("kg.removeGame")).clicked() {
                    out = Some(*g);
                }
            }
            list.retain(|g| Some(*g) != out);
        });
        if list.is_empty() {
            ui::help(ui, t.t("kg.noGames"));
        }
        let r = crate::hinted(ui, TextEdit::singleline(q).desired_width(360.0), t.t("kg.searchGames"));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t.t("kg.searchGames")));
        if r.changed() {
            self.typed = Some(Instant::now());
        }
        // asks when the typing stops
        if let Some(at) = self.typed {
            let left = Duration::from_millis(350).saturating_sub(at.elapsed());
            if left.is_zero() {
                self.typed = None;
                let q = q.trim().to_string();
                if q.chars().count() >= 2 {
                    k.go(move |k| {
                        let g: Vec<Game> = k.ask("GET", &format!("/api/steam/search?q={}", enc(&q)), None)?;
                        lock(&k.s).hits = g;
                        Ok(None)
                    });
                } else {
                    lock(&k.s).hits.clear();
                }
            } else {
                ui.ctx().request_repaint_after(left);
            }
        }
        for g in hits.iter().filter(|g| !list.contains(&g.id)).take(12).collect::<Vec<_>>() {
            if ui.add_enabled(list.len() < MAX_GAMES, egui::Button::new(format!("+ {}   {}", g.name, g.id)).frame(false)).clicked() {
                lock(&k.s).names.insert(g.id, g.name.clone());
                list.push(g.id);
            }
        }
        let close = ui.horizontal(|ui| {
            let save = ui::button(ui, &format!("{} ({}/{MAX_GAMES})", t.t("kg.save"), list.len()), idle).clicked();
            if save {
                k.change("PATCH", path, Some(json!({ "games": list })), None);
            }
            (save, ui::button(ui, t.t("kg.cancel"), true).clicked())
        });
        self.saving |= close.inner.0;
        if close.inner.1 {
            self.saving = false;
            self.edit = None;
        }
    }
}

impl dh_core::Page for Page {
    /// Warnings and the pause during games work with any page open.
    fn start(&mut self, ctx: &egui::Context) {
        let c = ctx.clone();
        let pt = crate::lang() == Lang::Pt;
        let k = Arc::new(Kg::open(settings::data_dir().join("kakugan.json"), &settings::electron_dir(), pt, move || c.request_repaint()));
        self.k = Some(k.clone());
        std::thread::spawn(move || k.watch());
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        if self.k.is_none() {
            self.start(ui.ctx());
        }
        let k = self.k.clone().expect("just made");
        let (status, offers, me, dash, names, hits, msg, busy, loaded, ended, fresh, qr, mut warn, mut pause) = {
            let s = lock(&k.s);
            (s.status.clone(), s.offers.clone(), s.me.clone(), s.dash.clone(), s.names.clone(), s.hits.clone(), s.msg.clone(), s.busy > 0, s.loaded, s.ended, s.fresh, s.qr.as_ref().map(|q| q.0.clone()), s.d.notify, s.d.auto_pause)
        };
        if !loaded && !busy {
            k.go(|k| k.load().map(|()| None));
        }
        // the accounts change by themselves
        if me.is_some() && !busy && ui.input(|i| i.focused) {
            match Duration::from_secs(30).checked_sub(fresh.map_or(Duration::MAX, |f| f.elapsed())) {
                Some(left) if !left.is_zero() => ui.ctx().request_repaint_after(left),
                _ => {
                    lock(&k.s).fresh = Some(Instant::now()); // a refusal also waits 30 s
                    let keep = msg.clone();
                    k.go(move |k| {
                        k.dashboard()?;
                        match keep {
                            Some(Ok(m)) => Ok(Some(m)),
                            _ => Ok(None),
                        }
                    });
                }
            }
        }
        ui::title(ui, "Kakugan", t.t("kg.subtitle"));
        ui.horizontal(|ui| {
            if ui::button(ui, t.t("kg.refresh"), !busy).clicked() {
                k.go(|k| k.load().map(|()| None));
            }
            if let Some(s) = &status {
                let up = dash.as_ref().map_or(s.asf_online, |d| d.asf_online);
                ui.label(RichText::new(t.t(if up { "kg.farmOnline" } else { "kg.farmOffline" })).color(if up { P.ok } else { P.warn }));
            } else if busy {
                ui.label(t.t("kg.loading"));
            }
            if busy {
                dh_core::ui::spinner(ui);
            }
        });
        match &msg {
            Some(Ok(m)) => ui::notice(ui, P.ok, m.of(t)),
            Some(Err(m)) => ui::notice(ui, P.bad, m.of(t)),
            None => {}
        }
        match &me {
            None if loaded => ui::card(ui, |ui| {
                ui::section(ui, t.t("kg.login.title"));
                if ended {
                    ui::notice(ui, P.warn, t.tx("Sua sessão terminou. Entre de novo para ver as contas e receber avisos.", "Your session ended. Sign in again to see the accounts and get warnings."));
                }
                let l = ui.label("E-mail");
                ui.add(TextEdit::singleline(&mut self.login.0).char_limit(200).desired_width(320.0)).labelled_by(l.id);
                let l = ui.label(t.t("kg.login.password"));
                let e = ui.add(TextEdit::singleline(&mut self.login.1).password(true).char_limit(200).desired_width(320.0)).labelled_by(l.id);
                let enter = e.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                ui.horizontal(|ui| {
                    let ready = !busy && self.login.0.contains('@') && !self.login.1.is_empty();
                    if ui::primary(ui, t.t("kg.login.submit"), ready).clicked() || enter && ready {
                        let body = json!({ "email": self.login.0.trim(), "password": std::mem::take(&mut self.login.1) });
                        k.go(move |k| {
                            let me = k.ask("POST", "/api/auth/login", Some(body))?;
                            lock(&k.s).me = Some(me);
                            k.dashboard().map(|()| None)
                        });
                    }
                    if ui::button(ui, t.t("kg.login.create"), true).clicked() {
                        site("/criar-conta");
                    }
                });
                ui::help(ui, t.t("kg.login.note"));
            }),
            None => {}
            Some(me) => {
                ui.horizontal(|ui| {
                    ui.label(format!("{} {} ({})", t.t("kg.signedAs"), me.name, me.email));
                    if ui::button(ui, t.t("kg.openPanel"), true).clicked() {
                        site("/painel");
                    }
                    if ui::button(ui, t.t("kg.logout"), !busy).clicked() {
                        k.go(|k| {
                            // after this nobody here could turn them back on
                            let back = k.resume();
                            let r = k.tell("POST", "/api/auth/logout", Some(json!({})));
                            k.keep(None); // this PC forgets it either way
                            lock(&k.s).ended = false;
                            r?;
                            back.map(|()| None).map_err(|e| Refused { code: e.code, say: say!("Você saiu, mas uma conta pausada pelo jogo pode ter ficado parada. Confira no site.", "You signed out, but an account paused for the game may still be paused. Check on the website.") })
                        });
                    }
                });
                let a = dh_core::ui::check(ui, &mut warn, t.t("kg.pref.notify")).changed();
                let b = dh_core::ui::check(ui, &mut pause, t.tx("Pausar o farm enquanto um jogo da Biblioteca estiver aberto", "Pause the farm while a Library game is open")).changed();
                if a || b {
                    let mut s = lock(&k.s);
                    (s.d.notify, s.d.auto_pause) = (warn, pause);
                    k.save(&mut s);
                }
                if let Some(d) = &dash {
                    if !d.asf_online {
                        ui::notice(ui, P.warn, t.t("kg.asfDown"));
                    }
                    if d.plans.is_empty() {
                        ui::help(ui, t.t("kg.noPlans"));
                    }
                    for p in &d.plans {
                        ui::card(ui, |ui| {
                            ui::section(ui, &p.name);
                            let mut line = format!("{} {}", t.t("kg.until"), date(&p.expires_at, t.lang));
                            if p.kind == "HOURS" {
                                line += &format!("   {} {}", ((p.minutes_total - p.minutes_used) / 60).max(0), t.t("kg.hoursLeft"));
                            }
                            line += &format!("   {}/{} {}", p.accounts.len(), p.slots, t.t("kg.accounts"));
                            ui::help(ui, &line);
                            if !p.active {
                                ui.label(RichText::new(t.t("kg.expired")).color(P.warn));
                            } else if p.accounts.len() < p.slots && ui::primary(ui, t.t("kg.connect"), true).clicked() {
                                k.sign_in(json!({ "planId": p.id }));
                            }
                            if p.accounts.is_empty() {
                                ui::help(ui, t.t("kg.noAccounts"));
                            }
                            for a in &p.accounts {
                                ui.push_id(&a.id, |ui| self.account(ui, t, &k, p, a, &names, &hits, !busy));
                            }
                        });
                    }
                }
            }
        }
        if !offers.is_empty() {
            ui.add_space(8.0);
            ui::section(ui, t.t("kg.plans"));
            ui.columns(2, |c| {
                for (i, p) in offers.iter().enumerate() {
                    ui::card(&mut c[i % 2], |ui| {
                        ui.horizontal(|ui| (ui.label(RichText::new(&p.name).color(P.strong)), ui.label(RichText::new(price(p.price_cents)).color(if p.highlight { P.corona } else { P.text }))));
                        ui::help(ui, &p.summary);
                        for f in &p.features {
                            ui.label(RichText::new(format!("·  {f}")).size(12.5).color(P.soft));
                        }
                        // the id goes in an address
                        if ui::button(ui, t.t("kg.buy"), p.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')).clicked() {
                            site(&format!("/assinar/{}", p.id));
                        }
                    });
                }
            });
        }
        ui::help(ui, t.t("kg.risk"));

        if let Some(a) = qr {
            let m = ui::modal(ui.ctx(), egui::Id::unique("kg-qr")).show(ui.ctx(), |ui| {
                ui.set_width(340.0);
                ui::section(ui, t.t("kg.qr.title"));
                ui::help(ui, t.t("kg.qr.howto"));
                ui.vertical_centered(|ui| match (&a.error, a.state.as_str(), &a.qr_url) {
                    (Some(e), _, _) => ui::notice(ui, P.bad, e),
                    (_, "failed", _) => ui::notice(ui, P.bad, t.t("kg.err.generic")),
                    (_, "scanned", _) => _ = ui.label(t.t("kg.qr.scanned")),
                    (_, _, Some(u)) => crate::qr(ui, u, 240.0, t.t("kg.qr.alt")),
                    _ => _ = dh_core::ui::spinner(ui),
                });
                ui::button(ui, t.t("kg.cancel"), true).clicked()
            });
            if m.inner || m.should_close() {
                if let Some(q) = lock(&k.s).qr.take() {
                    q.1.store(true, Relaxed);
                }
            }
        }
        if let Some(a) = &self.remove {
            let text = format!("{}\n{}", a.name(), t.tx("O Kakugan esquece esta conta e para de farmar nela. Para voltar, é preciso entrar com o QR Code de novo.", "Kakugan forgets this account and stops farming on it. To come back it must sign in with the QR code again."));
            if let Some(yes) = ui::confirm(ui.ctx(), t, "kg-remove", t.tx("Remover a conta do Kakugan?", "Remove the account from Kakugan?"), &text, t.t("kg.removeConfirm")) {
                if yes {
                    k.change("DELETE", format!("/api/accounts/{}", enc(&a.id)), None, Some(t.t("kg.removed").to_string().into()));
                }
                self.remove = None;
            }
        }
    }
}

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
        assert_eq!(price(1290), "R$ 12,90");
    }

    fn a_pause(b: &[u8]) -> bool {
        b.ends_with(b"true}")
    }
    /// Nothing goes to the real site: a server inside the test answers.
    #[test]
    fn session_and_pause() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let log: Arc<Mutex<Vec<String>>> = Default::default();
        let seen = log.clone();
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let seen = seen.clone();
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
                    let signed = low.contains("cookie: kg_sess=tok");
                    lock(&seen).push(format!("{first} {}{}", String::from_utf8_lossy(&b), if signed { " signed" } else { "" }));
                    let (code, extra, a) = match first.as_str() {
                        "POST /api/auth/login" => (200, "Set-Cookie: kg_sess=tok; Path=/; HttpOnly\r\n", json!({ "id": "1", "name": "Eu", "email": "a@b" })),
                        "GET /api/dashboard" => (200, "", json!({ "asfOnline": true, "plans": [{ "id": "p", "active": true, "accounts": [{ "id": "bad", "state": "online" }, { "id": "a/1", "state": "online" }, { "id": "b", "state": "paused" }] }] })),
                        // one account refuses: the others are still paused
                        "PATCH /api/accounts/bad" if a_pause(&b) => (500, "", json!({})),
                        "GET /api/me" => (401, "", json!({ "error": "sessão vencida" })),
                        _ => (200, "", json!({ "ok": true })),
                    };
                    let a = a.to_string();
                    write!(w, "HTTP/1.1 {code} x\r\n{extra}Content-Length: {}\r\n\r\n{a}", a.len()).unwrap();
                }
                });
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
        std::fs::remove_dir_all(dir).unwrap();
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
