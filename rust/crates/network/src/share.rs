//! Susuya (susuya.darkhub.ink): files by link, and pictures of the screen by hotkey.
//! Nothing leaves the PC without a click on send, or without the automatic sending the user turned on.
use crate::hotkey::Recorder;
use crate::picture::{From as Pic, Pictures};
use crate::{Say, lock, notify, say, shot};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, proc, settings, sys};
use eframe::egui::{self, RichText, Ui};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SITE: &str = "https://susuya.darkhub.ink";

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Config {
    hotkey: String,
    region_hotkey: String,
    folder: PathBuf,
    auto_upload: bool,
    /// image, link, both, none
    clip: String,
    sound: bool,
    ttl: u64,
    monitor: String,
    region_monitor: String,
    region_upscale: String,
    upscale_method: String,
    /// off, region, all
    ai_enhance: String,
    ai_quality: String,
    ai_style: String,
}
impl Default for Config {
    fn default() -> Self {
        let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
        let s = String::from;
        Self { hotkey: s("Ctrl+Shift+F12"), region_hotkey: s("Ctrl+Shift+F11"), folder: home.join(r"Pictures\DarkHub Screenshots"), auto_upload: false, clip: s("image"), sound: true, ttl: 3600, monitor: s("cursor"), region_monitor: s("all"), region_upscale: s("auto"), upscale_method: s("sharp"), ai_enhance: s("region"), ai_quality: s("fast"), ai_style: s("photo") }
    }
}

#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Link {
    pub id: String,
    name: String,
    size: u64,
    kind: String,
    pub expires_at: i64,
    /// Lets this PC delete the file; encrypted by Windows.
    pub token: String,
}
impl Link {
    fn direct(&self) -> String {
        format!("{SITE}/d/{}", self.id)
    }
    fn page(&self) -> String {
        format!("{SITE}/f/{}", self.id)
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    config: Config,
    links: Vec<Link>,
    imported: bool,
}

struct Sending {
    n: u64,
    name: String,
    sent: Arc<AtomicU64>,
    total: u64,
    cancel: Arc<AtomicBool>,
}
#[derive(Default)]
struct State {
    d: Saved,
    sending: Vec<Sending>,
    shots: Vec<(PathBuf, u64)>,
    /// Pictures being enhanced, and how far.
    ai: Vec<(PathBuf, f32)>,
    msg: Option<Result<Say, Say>>,
    keys: Option<Keys>,
    taking: bool,
    /// A hotkey is being recorded: pressing it must not take a picture.
    quiet: Option<Instant>,
}

struct Share {
    s: Mutex<State>,
    file: PathBuf,
    /// The GPU does one picture at a time.
    gpu: Mutex<()>,
    wake: Box<dyn Fn() + Send + Sync>,
    pt: bool,
}

/// `DarkHub.HotkeyWatch.exe` only watches the keyboard: the game in front still gets the key.
struct Keys {
    child: std::process::Child,
    _group: Option<proc::Group>,
}
impl Drop for Keys {
    fn drop(&mut self) {
        _ = self.child.kill(); // may have ended by itself
        _ = self.child.wait();
    }
}

/// A key that writes or moves the cursor, alone or with Shift: as a hotkey it would go off while the user types.
fn typing(k: &str) -> bool {
    let k = k.strip_prefix("Shift+").unwrap_or(k);
    k.chars().count() == 1 || k.strip_prefix("Num").is_some_and(|n| n.len() == 1) || ["Space", "Enter", "Backspace", "Tab", "Delete", "Up", "Down", "Left", "Right"].contains(&k)
}

/// "ctrl+shift+f6" as "Ctrl+Shift+F6"; `None` when it cannot be watched. Esc is reserved.
pub(crate) fn hotkey(s: &str) -> Option<String> {
    const MODS: [(&str, &[&str]); 4] = [("Ctrl", &["CTRL", "CONTROL"]), ("Alt", &["ALT"]), ("Shift", &["SHIFT"]), ("Win", &["WIN", "SUPER", "META"])];
    const NAMED: [&str; 26] = ["Mouse4", "Mouse5", "MouseMiddle", "Space", "Tab", "Enter", "Backspace", "Insert", "Delete", "Home", "End", "PageUp", "PageDown", "Up", "Down", "Left", "Right", "CapsLock", "ScrollLock", "Pause", "PrintScreen", "NumAdd", "NumSub", "NumMult", "NumDiv", "NumDec"];
    let (mut mods, mut main) = ([false; 4], None);
    for p in s.split('+').map(str::trim) {
        let up = p.to_ascii_uppercase();
        if let Some(i) = MODS.iter().position(|m| m.1.contains(&up.as_str())) {
            mods[i] = true;
            continue;
        }
        let n = |s: &str| s.parse::<u32>().ok();
        let key = if up.len() == 1 && up.bytes().all(|b| b.is_ascii_alphanumeric()) || up.strip_prefix('F').and_then(n).is_some_and(|n| (1..=24).contains(&n)) || ["-", "=", ",", ".", "/", ";", "'", "[", "]", "\\", "`"].contains(&p) {
            up
        } else if let Some(d) = up.strip_prefix("NUM").filter(|d| d.len() == 1 && n(d).is_some()) {
            format!("Num{d}")
        } else {
            NAMED.iter().find(|k| k.eq_ignore_ascii_case(p))?.to_string()
        };
        if main.replace(key).is_some() {
            return None;
        }
    }
    let main = main?;
    Some(MODS.iter().zip(mods).filter(|x| x.1).map(|x| x.0.0.to_string()).chain([main]).collect::<Vec<_>>().join("+"))
}

fn protect(s: &str) -> Result<String, Say> {
    Ok(B64.encode(sys::protect(s.as_bytes())?))
}
pub(crate) fn reveal(s: &str) -> Option<String> {
    String::from_utf8(sys::unprotect(&B64.decode(s).ok()?).ok()?).ok()
}

/// Settings and links of the Electron edition, read only.
fn import(d: &mut Saved, dir: &Path) {
    let read = |f: &str| std::fs::read(dir.join(f)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    if let Some(v) = read("share.json") {
        if let Ok(c) = serde_json::from_value::<Config>(v.clone()) {
            d.config = c;
        }
        let def = Config::default();
        // the old edition saved these without the user choosing them
        if v["ttlChosen"] != true || ![3600, 21600, 86400].contains(&d.config.ttl) {
            d.config.ttl = def.ttl;
        }
        if v["regionMonitorChosen"] != true {
            d.config.region_monitor = def.region_monitor;
        }
        if !d.config.folder.is_absolute() {
            d.config.folder = def.folder;
        }
        if hotkey(&d.config.hotkey).is_none() || hotkey(&d.config.region_hotkey).is_none() || d.config.hotkey == d.config.region_hotkey {
            (d.config.hotkey, d.config.region_hotkey) = (def.hotkey, def.region_hotkey);
        }
    }
    for v in read("susuya-history.json").iter().flat_map(|v| v.as_array().into_iter().flatten()) {
        let Ok(mut l) = serde_json::from_value::<Link>(v.clone()) else { continue };
        l.token = v["deleteToken"].as_str().and_then(|t| protect(t).ok()).unwrap_or_default();
        if good_id(&l.id) {
            d.links.push(l);
        }
    }
}
/// It goes in addresses: only what an id can have.
fn good_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 80 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

// The site's protocol

pub(crate) struct Client {
    site: String,
    a: ureq::Agent,
}
impl Client {
    pub fn new() -> Self {
        Self { site: SITE.into(), a: crate::api(Duration::from_secs(600)) }
    }
    #[cfg(test)]
    pub fn local(site: String) -> Self {
        Self { site, a: ureq::Agent::config_builder().http_status_as_error(false).build().into() }
    }
    fn gone(e: ureq::Error) -> Say {
        let e = crate::downloads::net(e);
        Say { pt: format!("O Susuya não respondeu. {}", e.pt), en: format!("Susuya did not answer. {}", e.en) }
    }
    /// A file, as a stream.
    pub fn get(&self, path: &str) -> Result<ureq::http::Response<ureq::Body>, Say> {
        self.a.get(format!("{}{path}", self.site)).config().max_redirects(3).build().call().map_err(Self::gone)
    }
    fn answer(r: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Value, Say> {
        let mut r = r.map_err(Self::gone)?;
        let v: Value = r.body_mut().with_config().limit(1 << 20).read_json().unwrap_or_default();
        match r.status().as_u16() {
            200..=299 => Ok(v),
            c => Err(v["error"].as_str().map_or_else(|| say!("O Susuya respondeu HTTP {}.", "Susuya answered HTTP {}.", c), |e| e.to_string().into())),
        }
    }

    /// Reads the file piece by piece: a large one never sits in memory. Stops within a moment of `cancel`.
    pub fn send(&self, file: &Path, ttl: u64, sent: &AtomicU64, cancel: &AtomicBool) -> Result<Link, Say> {
        let size = file.metadata()?.len();
        let cfg = Self::answer(self.a.get(format!("{}/api/config", self.site)).call())?;
        let max = cfg["maxFileSize"].as_u64().unwrap_or(600 << 20);
        if size == 0 {
            return Err(say!("O arquivo está vazio.", "The file is empty."));
        }
        if size > max {
            return Err(say!("O arquivo passa do limite de {} MB.", "The file is over the {} MB limit.", max >> 20));
        }
        let offered: Vec<u64> = cfg["ttlOptions"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
        let ttl = if offered.is_empty() || offered.contains(&ttl) { ttl } else { offered[0] };
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let s = Self::answer(self.a.post(format!("{}/api/uploads", self.site)).send_json(json!({ "name": name, "size": size, "mime": mime(&name), "ttl": ttl })))?;
        let (id, token) = (s["id"].as_str().unwrap_or_default(), s["deleteToken"].as_str().unwrap_or_default());
        let (chunk, n) = (s["chunkSize"].as_u64().unwrap_or(0), s["totalChunks"].as_u64().unwrap_or(0));
        // the pieces must cover the file exactly
        if !good_id(id) || token.is_empty() || chunk == 0 || n != size.div_ceil(chunk) {
            return Err(say!("O Susuya deu uma resposta que não faz sentido.", "Susuya gave an answer that makes no sense."));
        }
        let go = || -> Result<Link, Say> {
            let next = AtomicU64::new(0);
            let halt = AtomicBool::new(false);
            std::thread::scope(|sc| {
                let all: Vec<_> = (0..n.min(3))
                    .map(|_| {
                        sc.spawn(|| -> Result<(), Say> {
                            loop {
                                let i = next.fetch_add(1, Relaxed);
                                if i >= n || halt.load(Relaxed) {
                                    return Ok(());
                                }
                                let len = chunk.min(size - i * chunk);
                                for attempt in 1.. {
                                    let mut f = std::fs::File::open(file)?;
                                    f.seek(SeekFrom::Start(i * chunk))?;
                                    let mut body = Counted { r: f.take(len), here: 0, sent, cancel, halt: &halt };
                                    let r = Self::answer(self.a.put(format!("{}/api/uploads/{id}/chunks/{i}", self.site)).header("Content-Type", "application/octet-stream").header("Content-Length", len.to_string()).send(ureq::SendBody::from_reader(&mut body)));
                                    let here = body.here;
                                    let Err(e) = r else { break };
                                    sent.fetch_sub(here, Relaxed); // it will be sent again
                                    if cancel.load(Relaxed) || halt.load(Relaxed) || attempt >= 3 {
                                        halt.store(true, Relaxed);
                                        return Err(e);
                                    }
                                    std::thread::sleep(Duration::from_secs(attempt));
                                }
                            }
                        })
                    })
                    .collect();
                all.into_iter().map(|t| t.join().unwrap_or_else(|_| Err(say!("O envio parou.", "The upload stopped.")))).collect::<Result<Vec<()>, Say>>()
            })?;
            if cancel.load(Relaxed) {
                return Err(cancelled());
            }
            let d = Self::answer(self.a.post(format!("{}/api/uploads/{id}/complete", self.site)).send_empty())?;
            let l = Link { id: d["id"].as_str().unwrap_or_default().into(), name: d["name"].as_str().unwrap_or(&name).into(), size, kind: d["kind"].as_str().unwrap_or_default().into(), expires_at: d["expiresAt"].as_i64().unwrap_or(now() + ttl as i64 * 1000), token: protect(token)? };
            if good_id(&l.id) { Ok(l) } else { Err(say!("O Susuya não devolveu o link.", "Susuya did not return the link.")) }
        };
        go().map_err(|e| {
            // no half file stays there; if this also fails, the site drops unfinished ones by itself
            _ = self.a.delete(format!("{}/api/uploads/{id}", self.site)).call();
            if cancel.load(Relaxed) { cancelled() } else { e }
        })
    }

    pub fn delete(&self, id: &str, token: &str) -> Result<(), Say> {
        let r = self.a.delete(format!("{}/api/files/{id}", self.site)).header("x-delete-token", token).call();
        // already gone is what was wanted
        if r.as_ref().is_ok_and(|r| [404, 410].contains(&r.status().as_u16())) { Ok(()) } else { Self::answer(r).map(|_| ()) }
    }
}
fn cancelled() -> Say {
    say!("Envio cancelado.", "Upload cancelled.")
}

struct Counted<'a> {
    r: std::io::Take<std::fs::File>,
    here: u64,
    sent: &'a AtomicU64,
    cancel: &'a AtomicBool,
    halt: &'a AtomicBool,
}
impl Read for Counted<'_> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        if self.cancel.load(Relaxed) || self.halt.load(Relaxed) {
            return Err(std::io::Error::other("cancelled"));
        }
        let n = self.r.read(b)?;
        self.here += n as u64;
        self.sent.fetch_add(n as u64, Relaxed);
        Ok(n)
    }
}

fn mime(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|x| x.1.to_lowercase()).unwrap_or_default().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "mp4" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "7z" => "application/x-7z-compressed",
        "rar" => "application/vnd.rar",
        "txt" | "log" => "text/plain",
        "json" => "application/json",
        _ => "application/octet-stream",
    }
}

/// At most this many files at once: a whole folder dropped by mistake does not go out.
const MANY: usize = 20;
/// What can be sent, and why the rest stays.
fn sendable(files: Vec<PathBuf>) -> (Vec<PathBuf>, Vec<Say>) {
    let (mut ok, other): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| f.is_file());
    let mut bad = vec![];
    if !other.is_empty() {
        bad.push(say!("Pastas não são enviadas ({}). Compacte em .zip e envie o arquivo.", "Folders are not sent ({}). Zip them and send the file.", other.len()));
    }
    if ok.len() > MANY {
        bad.push(say!("Só os primeiros {} arquivos foram enviados; {} ficaram de fora.", "Only the first {} files were sent; {} were left out.", MANY, ok.len() - MANY));
        ok.truncate(MANY);
    }
    (ok, bad)
}
/// One message for the whole batch: what went and everything that did not.
fn sent_text(n: usize, bad: &[Say]) -> Result<Say, Say> {
    let ok = match n {
        0 => None,
        1 => Some(say!("Link de download direto copiado.", "Direct download link copied.")),
        n => Some(say!("{} links de download direto copiados, um por linha.", "{} direct download links copied, one per line.", n)),
    };
    let all = |f: fn(&Say) -> &String| ok.iter().chain(bad).map(|s| f(s).as_str()).collect::<Vec<_>>().join("\n");
    let m = Say::new(all(|s| &s.pt), all(|s| &s.en));
    if bad.is_empty() { Ok(m) } else { Err(m) }
}

// Real-ESRGAN, on the graphics card and offline

fn upscaler() -> Option<PathBuf> {
    // installed beside the app; in the repository, where scripts/fetch-realesrgan.ps1 puts it
    ["realesrgan", "vendor/realesrgan"].iter().filter_map(|d| sys::bundled(&format!("{d}/realesrgan-ncnn-vulkan.exe"))).find(|e| e.with_file_name("models").join("realesrgan-x4plus.param").is_file())
}
/// Model, what it multiplies by, and the size to keep. Areas come out at 4x, whole screens at 2x.
fn plan(w: u32, h: u32, region: bool, max: bool, anime: bool) -> (&'static str, u32, u32) {
    let long = w.max(h);
    let out = if (region || long <= 1200) && long * 4 <= 8192 { 4 } else { 2 };
    match (max, out) {
        (true, _) => (if anime { "realesrgan-x4plus-anime" } else { "realesrgan-x4plus" }, 4, out),
        (_, 4) => ("realesr-animevideov3-x4", 4, 4),
        _ => ("realesr-animevideov3-x2", 2, 2),
    }
}
fn percent(line: &str) -> Option<f32> {
    let end = line.find('%')?;
    let start = line[..end].rfind(|c: char| !c.is_ascii_digit() && c != '.' && c != ',').map_or(0, |i| i + 1);
    line[start..end].replace(',', ".").parse().ok().map(|p: f32| p.min(100.0))
}

impl Share {
    fn open(file: PathBuf, electron: &Path, pt: bool, wake: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        let mut msg = None;
        let mut d = match settings::read(&file) {
            Ok(Some(b)) => serde_json::from_slice::<Saved>(&b).unwrap_or_else(|_| {
                let kept = file.with_extension("damaged.json");
                _ = std::fs::rename(&file, &kept); // kept to be looked at
                msg = Some(Err(say!("Os ajustes e os links do Susuya estavam danificados e voltaram ao padrão. O arquivo antigo ficou em {}", "The Susuya settings and links were damaged and are back to the defaults. The old file is in {}", kept.display())));
                Saved { imported: true, ..Default::default() }
            }),
            _ => Saved::default(),
        };
        if !d.imported {
            import(&mut d, electron);
            d.imported = true;
        }
        let me = Arc::new(Self { s: Mutex::new(State { d, msg, ..Default::default() }), file, gpu: Mutex::new(()), wake: Box::new(wake), pt });
        me.look();
        me
    }
    fn say<'a>(&self, s: &'a Say) -> &'a str {
        if self.pt { &s.pt } else { &s.en }
    }
    fn tell(&self, m: Result<Say, Say>) {
        lock(&self.s).msg = Some(m);
        (self.wake)();
    }
    fn change(&self, f: impl FnOnce(&mut Saved)) {
        let mut s = lock(&self.s);
        f(&mut s.d);
        let r = settings::write_atomic(&self.file, &serde_json::to_vec_pretty(&s.d).expect("plain data"));
        if let Err(e) = r {
            s.msg = Some(Err(say!("Não foi possível salvar: {}", "Could not save: {}", e)));
        }
    }
    /// Reads the folder of pictures again.
    fn look(&self) {
        let dir = lock(&self.s).d.config.folder.clone();
        let mut l: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("png"))).filter_map(|e| e.metadata().ok().map(|m| (m.modified().ok(), e.path(), m.len()))).collect();
        l.sort_by(|a, b| b.0.cmp(&a.0));
        lock(&self.s).shots = l.into_iter().take(12).map(|x| (x.1, x.2)).collect();
        (self.wake)();
    }

    fn bind(self: &Arc<Self>) {
        lock(&self.s).keys = None;
        let c = lock(&self.s).d.config.clone();
        let go = || -> Option<Keys> {
            let mut child = proc::hidden(sys::bundled("electron/services/DarkHub.HotkeyWatch.exe")?).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().ok()?;
            let group = proc::Group::new(&child);
            let i = child.stdin.as_mut()?;
            for (id, k) in [("shot", &c.hotkey), ("shotRegion", &c.region_hotkey)] {
                if let Some(k) = hotkey(k) {
                    writeln!(i, "SET {id} {k}").ok()?;
                }
            }
            i.flush().ok()?;
            let out = child.stdout.take()?;
            let me = Arc::downgrade(self);
            std::thread::spawn(move || {
                for l in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                    let v: Value = serde_json::from_str(&l).unwrap_or_default();
                    if v["event"] == "hotkey"
                        && let Some(me) = me.upgrade()
                        && lock(&me.s).quiet.is_none_or(|q| q < Instant::now())
                    {
                        me.take(v["id"] == "shotRegion");
                    }
                }
            });
            Some(Keys { child, _group: group })
        };
        let k = go();
        lock(&self.s).keys = k;
    }

    fn take(self: &Arc<Self>, region: bool) {
        // the hotkey pressed twice opens one selection only
        if std::mem::replace(&mut lock(&self.s).taking, true) {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let r = me.picture(region);
            lock(&me.s).taking = false;
            if let Err(e) = r {
                notify("DarkHub", me.say(&e));
                me.tell(Err(e));
            }
        });
    }
    fn picture(self: &Arc<Self>, region: bool) -> Result<(), Say> {
        let c = lock(&self.s).d.config.clone();
        let Some(i) = shot::take(if region { &c.region_monitor } else { &c.monitor }, region)? else { return Ok(()) };
        let ai = upscaler().is_some() && (c.ai_enhance == "all" || c.ai_enhance == "region" && region);
        if c.sound {
            std::thread::spawn(shot::shutter);
        }
        let n = if region && !ai { shot::factor(i.width(), i.height(), &c.region_upscale) } else { 1 };
        let i = shot::enlarge(i, n, c.upscale_method == "smooth");
        let f = shot::save(&c.folder, &i)?;
        let copies = matches!(c.clip.as_str(), "image" | "both") || c.clip == "link" && !c.auto_upload;
        let stamp = if copies { Some(shot::clipboard(Some(&i), None)?) } else { None };
        let (w, h) = i.dimensions();
        let name = f.file_name().expect("has a name").to_string_lossy().into_owned();
        self.look();
        if ai {
            self.tell(Ok(say!("Print {}x{} salvo; aprimorando com IA...", "Screenshot {}x{} saved; enhancing with AI...", w, h)));
            let (f, i, better) = match self.enhance(&f, region) {
                Ok((f, i)) => {
                    // only if it is still the picture this put there
                    if stamp == Some(shot::clipboard_now()) {
                        shot::clipboard(Some(&i), None)?;
                    }
                    (f, i, true)
                }
                Err(e) => {
                    self.tell(Err(e));
                    (f, i, false)
                }
            };
            return if c.auto_upload { self.post(&f, &i, &c) } else { notify(self.say(&if better { say!("Print aprimorado", "Screenshot enhanced") } else { say!("Print salvo sem aprimorar", "Screenshot saved, not enhanced") }), &f.file_name().unwrap_or_default().to_string_lossy()); Ok(()) };
        }
        if c.auto_upload {
            return self.post(&f, &i, &c);
        }
        self.tell(Ok(say!("Print {}x{} salvo.", "Screenshot {}x{} saved.", w, h)));
        notify(self.say(&say!("Print salvo", "Screenshot saved")), &format!("{w}x{h}  {name}"));
        Ok(())
    }
    /// Sends a picture that was just taken and puts the link where the user chose.
    fn post(self: &Arc<Self>, f: &Path, i: &image::RgbaImage, c: &Config) -> Result<(), Say> {
        let l = self.upload(f)?;
        match c.clip.as_str() {
            "link" => _ = shot::clipboard(None, Some(&l.direct()))?,
            "both" => _ = shot::clipboard(Some(i), Some(&l.direct()))?,
            _ => {}
        }
        let copied = matches!(c.clip.as_str(), "link" | "both");
        let m = if copied { say!("Print enviado ao Susuya; link copiado.", "Screenshot sent to Susuya; link copied.") } else { say!("Print enviado ao Susuya.", "Screenshot sent to Susuya.") };
        notify("DarkHub", self.say(&m));
        self.tell(Ok(m));
        Ok(())
    }

    fn upload(self: &Arc<Self>, f: &Path) -> Result<Link, Say> {
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Relaxed);
        let _busy = proc::Busy::new("o envio de arquivos ao Susuya", "the upload of files to Susuya");
        let (sent, cancel) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)));
        let ttl = {
            let mut s = lock(&self.s);
            s.sending.push(Sending { n, name: f.file_name().unwrap_or_default().to_string_lossy().into(), sent: sent.clone(), total: f.metadata().map_or(1, |m| m.len()), cancel: cancel.clone() });
            s.d.config.ttl
        };
        (self.wake)();
        let r = Client::new().send(f, ttl, &sent, &cancel);
        lock(&self.s).sending.retain(|x| x.n != n);
        if let Ok(l) = &r {
            self.change(|d| {
                d.links.retain(|x| x.expires_at > now());
                d.links.insert(0, l.clone());
                d.links.truncate(100);
            });
        }
        (self.wake)();
        r
    }
    /// Sends files one after the other; every link goes to the clipboard, one per line.
    fn send(self: &Arc<Self>, files: Vec<PathBuf>) {
        let me = self.clone();
        std::thread::spawn(move || {
            let (files, bad) = sendable(files);
            let (mut links, mut bad) = (vec![], bad);
            for f in &files {
                match me.upload(f) {
                    Ok(l) => links.push(l.direct()),
                    Err(e) => {
                        let n = f.file_name().unwrap_or_default().to_string_lossy();
                        bad.push(Say::new(format!("{n}: {}", e.pt), format!("{n}: {}", e.en)));
                    }
                }
            }
            if !links.is_empty()
                && let Err(e) = shot::clipboard(None, Some(&links.join("\r\n")))
            {
                bad.push(Say::new(format!("Os links estão na lista abaixo, mas não foram copiados: {}", e.pt), format!("The links are in the list below, but were not copied: {}", e.en)));
            }
            me.tell(sent_text(links.len(), &bad));
        });
    }

    fn enhance(&self, f: &Path, region: bool) -> Result<(PathBuf, image::RgbaImage), Say> {
        let exe = upscaler().ok_or_else(|| say!("O aprimorador por IA não está instalado nesta cópia do DarkHub.", "The AI enhancer is not installed in this copy of DarkHub."))?;
        let c = lock(&self.s).d.config.clone();
        lock(&self.s).ai.push((f.into(), 0.0));
        (self.wake)();
        let _one = lock(&self.gpu);
        let go = || -> Result<(PathBuf, image::RgbaImage), Say> {
            let bad = |e: image::ImageError| Say::from(e.to_string());
            let (w, h) = image::image_dimensions(f).map_err(bad)?;
            let (model, scale, out) = plan(w, h, region, c.ai_quality == "max", c.ai_style == "anime");
            let stem = f.file_stem().unwrap_or_default().to_string_lossy();
            let (tmp, end) = (f.with_file_name(format!("{stem}_ultra.tmp.png")), f.with_file_name(format!("{stem}_ultra.png")));
            let mut cmd = proc::hidden(&exe);
            std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000 | 0x4000); // hidden, and the game keeps the processor
            cmd.current_dir(exe.parent().expect("has a folder")).arg("-i").arg(f).arg("-o").arg(&tmp).args(["-n", model, "-s", &scale.to_string(), "-f", "png", "-m"]).arg(exe.with_file_name("models"));
            cmd.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped());
            let mut child = cmd.spawn()?;
            let _group = proc::Group::new(&child);
            // the progress goes to the error output
            let mut tail = String::new();
            for l in std::io::BufReader::new(child.stderr.take().expect("piped")).split(b'\n').map_while(Result::ok) {
                let l = String::from_utf8_lossy(&l).trim().to_string();
                if let Some(p) = percent(&l) {
                    lock(&self.s).ai.iter_mut().filter(|x| x.0 == f).for_each(|x| x.1 = p);
                    (self.wake)();
                } else if !l.is_empty() {
                    tail = l;
                }
            }
            let ok = child.wait()?.success();
            if !ok || !tmp.is_file() {
                _ = std::fs::remove_file(&tmp);
                return Err(say!("A IA não terminou a imagem: {}", "The AI did not finish the picture: {}", tail));
            }
            let mut i = image::open(&tmp).map_err(bad)?.to_rgba8();
            if out != scale {
                i = image::imageops::resize(&i, w * out, h * out, image::imageops::FilterType::Lanczos3);
                i.save(&tmp).map_err(bad)?;
            }
            std::fs::rename(&tmp, &end)?;
            Ok((end, i))
        };
        let r = go();
        lock(&self.s).ai.retain(|x| x.0 != f);
        self.look();
        r
    }
}

#[derive(Default)]
pub struct Page {
    e: Option<Arc<Share>>,
    load: Job<Arc<Share>>,
    bind: bool,
    displays: Job<(Vec<shot::Display>, bool)>,
    screens: Option<(Vec<shot::Display>, bool)>,
    rec: Recorder,
    pics: Pictures,
    qr: Option<String>,
    remove: Option<Link>,
}

fn choice(ui: &mut Ui, label: &str, value: &mut String, list: &[(&str, &str)]) {
    ui.horizontal(|ui| {
        let now = list.iter().find(|x| x.0 == value).map_or("--", |x| x.1).to_string();
        let r = dh_core::ui::combo(label).selected_text(now).width(230.0).show_ui(ui, |ui| {
            for (k, n) in list {
                dh_core::ui::choice(ui, value, k.to_string(), *n);
            }
        });
        let l = ui.label(label);
        r.response.labelled_by(l.id);
    });
}

impl Page {
    fn open(&mut self, ctx: &egui::Context) {
        let c = ctx.clone();
        let pt = crate::lang() == dh_core::i18n::Lang::Pt;
        let bind = std::mem::take(&mut self.bind);
        self.load.start(ctx, move || {
            let e = Share::open(settings::data_dir().join("share.json"), &settings::electron_dir(), pt, move || c.request_repaint());
            // here and not in `show`: the hotkeys work before this page is ever opened
            if bind {
                e.bind();
            }
            e
        });
    }

    fn links(&mut self, ui: &mut Ui, t: &I18n, e: &Arc<Share>, links: &[Link]) {
        ui::card(ui, |ui| {
            ui::section(ui, t.t("share.recent"));
            if links.is_empty() {
                ui::help(ui, t.t("share.none"));
            }
            for l in links {
                ui.horizontal_wrapped(|ui| {
                    let icon = match l.kind.as_str() { "image" => "FileImage", "video" => "Film", "audio" => "Music", "text" => "FileText", "archive" => "FileArchive", _ => "Package" };
                    self.pics.show(ui, (l.kind == "image").then(|| Pic::Web(format!("{SITE}/r/{}", l.id))), 40.0, icon);
                    ui.label(RichText::new(&l.name).color(P.strong));
                    let min = (l.expires_at - now()) / 60_000;
                    let left = if min >= 60 { t.t("share.expiresH").replace("{n}", &(min / 60).to_string()) } else { t.t("share.expiresM").replace("{n}", &min.max(1).to_string()) };
                    ui.label(RichText::new(format!("{}   {left}", t.bytes(l.size as f64))).color(P.muted));
                });
                ui.horizontal_wrapped(|ui| {
                    for (k, url, done) in [("share.copyDirect", l.direct(), "share.linkCopied"), ("share.copyPage", l.page(), "share.pageCopied")] {
                        if ui::button(ui, t.t(k), true).clicked() {
                            ui.ctx().copy_text(url);
                            lock(&e.s).msg = Some(Ok(t.t(done).to_string().into()));
                        }
                    }
                    if ui::button(ui, t.t("share.open"), true).clicked() {
                        sys::open_url(&l.page());
                    }
                    if ui::button(ui, t.t("share.qr"), true).clicked() {
                        self.qr = if self.qr.as_ref() == Some(&l.id) { None } else { Some(l.id.clone()) };
                    }
                    if ui::button(ui, t.t("share.delete"), !l.token.is_empty()).clicked() {
                        self.remove = Some(l.clone());
                    }
                });
                if self.qr.as_ref() == Some(&l.id) {
                    crate::qr(ui, &l.page(), 180.0, t.t("share.qrAlt"));
                    ui::help(ui, t.t("share.qrHelp"));
                }
            }
        });
    }

    fn options(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config) {
        let (screens, ai) = self.screens.clone().unwrap_or_default();
        let mut list: Vec<(String, String)> = vec![("cursor".into(), t.t("share.monitor.cursor").into()), ("primary".into(), t.t("share.monitor.primary").into()), ("all".into(), t.t("share.monitor.all").into())];
        list.extend(screens.iter().enumerate().map(|(i, d)| (d.key.clone(), format!("{}. {}  {}x{}", i + 1, d.name, d.at.right - d.at.left, d.at.bottom - d.at.top))));
        for (label, v) in [("share.monitor", &mut c.monitor), ("share.regionMonitor", &mut c.region_monitor)] {
            let mut l: Vec<(&str, &str)> = list.iter().map(|x| (x.0.as_str(), x.1.as_str())).collect();
            let old = v.clone();
            if !l.iter().any(|x| x.0 == old) {
                l.push((&old, t.t("share.monitor.gone")));
            }
            choice(ui, t.t(label), v, &l);
        }
        let mut clip = vec![("image", t.t("share.clip.image")), ("none", t.t("share.clip.none"))];
        if c.auto_upload {
            clip.extend([("link", t.t("share.clip.link")), ("both", t.t("share.clip.both"))]);
        }
        choice(ui, t.t("share.clip"), &mut c.clip, &clip);
        if c.clip == "both" {
            ui::help(ui, t.t("share.clip.bothHelp"));
        }
        if dh_core::ui::check(ui, &mut c.auto_upload, t.t("share.autoUpload")).changed() && !c.auto_upload && c.clip != "none" {
            c.clip = "image".into();
        }
        if c.auto_upload {
            ui::help(ui, t.tx("Todo print vai para o Susuya sozinho. Quem tiver o link pode abrir até ele expirar.", "Every screenshot goes to Susuya by itself. Whoever has the link can open it until it expires."));
        }
        dh_core::ui::check(ui, &mut c.sound, t.t("share.sound"));
        dh_core::ui::fold(t.tx("Qualidade", "Quality")).show(ui, |ui| {
            if ai {
                choice(ui, t.t("share.ai"), &mut c.ai_enhance, &[("region", t.t("share.ai.region")), ("all", t.t("share.ai.all")), ("off", t.t("share.ai.off"))]);
                if c.ai_enhance != "off" {
                    choice(ui, t.t("share.aiStyle"), &mut c.ai_style, &[("photo", t.t("share.aiStyle.photo")), ("anime", t.t("share.aiStyle.anime"))]);
                    choice(ui, t.t("share.aiQuality"), &mut c.ai_quality, &[("fast", t.t("share.aiQuality.fast")), ("max", t.t("share.aiQuality.max"))]);
                }
                ui::help(ui, t.t("share.aiHelp"));
            } else {
                ui::help(ui, t.tx("O aprimorador por IA (Real-ESRGAN) não veio nesta cópia do DarkHub.", "The AI enhancer (Real-ESRGAN) did not come with this copy of DarkHub."));
            }
            if !ai || c.ai_enhance == "off" {
                choice(ui, t.t("share.upscale"), &mut c.region_upscale, &[("auto", t.t("share.upscale.auto")), ("off", t.t("share.upscale.off")), ("2", "2x"), ("3", "3x"), ("4", "4x")]);
                if c.region_upscale != "off" {
                    choice(ui, t.t("share.upscaleMethod"), &mut c.upscale_method, &[("sharp", t.t("share.upscaleMethod.sharp")), ("smooth", t.t("share.upscaleMethod.smooth"))]);
                }
                ui::help(ui, t.t("share.upscaleHelp"));
            }
        });
    }
}

impl dh_core::Page for Page {
    /// The hotkeys work with any page open.
    fn start(&mut self, ctx: &egui::Context) {
        self.bind = true;
        self.open(ctx);
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        ui::title(ui, t.t("share.title"), t.t("share.subtitle"));
        let Some(e) = self.e.clone() else {
            match self.load.poll() {
                Some(Ok(e)) => self.e = Some(e),
                _ if !self.load.running() => self.open(ui.ctx()),
                _ => _ = dh_core::ui::spinner(ui),
            }
            ui.ctx().request_repaint();
            return;
        };
        if self.screens.is_none() && !self.displays.running() {
            self.displays.start(ui.ctx(), || (shot::displays(), upscaler().is_some()));
        }
        if let Some(Ok(d)) = self.displays.poll() {
            self.screens = Some(d);
        }
        let (mut c, links, shots, ai, msg, taking, keys) = {
            let mut s = lock(&e.s);
            let alive = s.keys.as_mut().is_some_and(|k| matches!(k.child.try_wait(), Ok(None)));
            (s.d.config.clone(), s.d.links.iter().filter(|l| l.expires_at > now()).cloned().collect::<Vec<_>>(), s.shots.clone(), s.ai.clone(), s.msg.clone(), s.taking, alive)
        };
        let before = c.clone();
        match &msg {
            Some(Ok(m)) => ui::notice(ui, P.ok, m.of(t)),
            Some(Err(m)) => ui::notice(ui, P.bad, m.of(t)),
            None => {}
        }

        ui::card(ui, |ui| {
            ui::section(ui, t.t("share.shots"));
            ui.horizontal(|ui| {
                if ui::primary(ui, t.t("share.captureRegion"), !taking).on_hover_text(t.t("share.captureRegionHelp")).clicked() {
                    e.take(true);
                }
                if ui::button(ui, t.t("share.captureNow"), !taking).clicked() {
                    e.take(false);
                }
                if ui::button(ui, t.t("share.openFolder"), true).clicked() && std::fs::create_dir_all(&c.folder).is_ok() {
                    sys::open_path(&c.folder);
                }
            });
            for (i, label) in [(1, "share.regionHotkey"), (0, "share.hotkey")] {
                ui.horizontal(|ui| {
                    let (now, other) = if i == 0 { (&mut c.hotkey, &c.region_hotkey) } else { (&mut c.region_hotkey, &c.hotkey) };
                    if let Some(k) = self.rec.row(ui, t, i, t.t(label), now) {
                        if !k.is_empty() && k == *other {
                            lock(&e.s).msg = Some(Err(say!("Esse atalho já é do outro print.", "The other screenshot already uses that hotkey.")));
                        } else if typing(&k) {
                            lock(&e.s).msg = Some(Err(say!("{} sozinho dispararia enquanto você digita. Junte Ctrl, Alt ou Win, ou use uma tecla F.", "{} alone would go off while you type. Add Ctrl, Alt or Win, or use an F key.", k)));
                        } else {
                            *now = k;
                        }
                    }
                    if !keys && !now.is_empty() {
                        ui.label(RichText::new(t.t("share.hotkeyOff")).color(P.warn));
                        if dh_core::ui::small(ui, t.tx("Religar", "Turn back on")).clicked() {
                            let e = e.clone();
                            std::thread::spawn(move || {
                                e.bind();
                                if lock(&e.s).keys.is_none() {
                                    e.tell(Err(say!("O vigia de atalhos do DarkHub não abriu. Um antivírus pode ter bloqueado; reinstalar o DarkHub traz o arquivo de volta.", "The DarkHub hotkey watcher did not open. An antivirus may have blocked it; reinstalling DarkHub brings the file back.")));
                                }
                                (e.wake)();
                            });
                        }
                    }
                });
            }
            if self.rec.on() {
                lock(&e.s).quiet = Some(Instant::now() + Duration::from_millis(500));
            }
            ui::help(ui, t.tx("Clique no atalho e pressione a tecla, a combinação ou o botão lateral do mouse. Esc cancela. O jogo em primeiro plano continua recebendo a tecla.", "Click the hotkey and press the key, combination or side mouse button. Esc cancels. The game in front still gets the key."));
            dh_core::ui::fold(t.tx("Opções do print", "Screenshot options")).show(ui, |ui| self.options(ui, t, &mut c));
            for (f, size) in &shots {
                ui.horizontal(|ui| {
                    let name = f.file_name().unwrap_or_default().to_string_lossy();
                    self.pics.show(ui, Some(Pic::File(f.clone())), 40.0, "FileImage");
                    if ui.link(name.as_ref()).clicked() {
                        sys::open_path(f);
                    }
                    ui.label(RichText::new(t.bytes(*size as f64)).font(theme::mono(11.5)).color(P.muted));
                    if let Some(a) = ai.iter().find(|a| a.0 == *f) {
                        ui::bar(ui, a.1 / 100.0, P.corona, 100.0);
                    } else if self.screens.as_ref().is_some_and(|s| s.1) && !name.ends_with("_ultra.png") && dh_core::ui::small(ui, t.t("share.aiEnhanceOne")).clicked() {
                        let (e, f) = (e.clone(), f.clone());
                        std::thread::spawn(move || {
                            let r = e.enhance(&f, false);
                            e.tell(r.map(|(_, i)| say!("Aprimorado: {}x{}", "Enhanced: {}x{}", i.width(), i.height())));
                        });
                    }
                    if dh_core::ui::small(ui, t.t("share.send")).clicked() {
                        e.send(vec![f.clone()]);
                    }
                });
            }
            if shots.is_empty() {
                ui::help(ui, t.t("share.noShots"));
            }
        });

        ui::card(ui, |ui| {
            ui::section(ui, t.tx("Enviar arquivos", "Send files"));
            ui.horizontal(|ui| {
                if ui::button(ui, t.t("share.pick"), true).clicked()
                    && let Some(f) = rfd::FileDialog::new().pick_files()
                {
                    e.send(f);
                }
                for h in [1, 6, 24] {
                    dh_core::ui::choice(ui, &mut c.ttl, h * 3600, t.t("share.ttlH").replace("{n}", &h.to_string()));
                }
            });
            ui::help(ui, t.tx("Ou solte arquivos nesta tela. Eles vão para susuya.darkhub.ink, e quem tiver o link pode baixar até ele expirar. Os links vão para a área de transferência.", "Or drop files on this screen. They go to susuya.darkhub.ink, and whoever has the link can download until it expires. The links go to the clipboard."));
            for s in &lock(&e.s).sending {
                ui.horizontal(|ui| {
                    ui.label(&s.name);
                    ui::bar(ui, s.sent.load(Relaxed) as f32 / s.total.max(1) as f32, P.corona, 220.0);
                    ui.label(RichText::new(format!("{} / {}", t.bytes(s.sent.load(Relaxed) as f64), t.bytes(s.total as f64))).color(P.muted));
                    if dh_core::ui::small(ui, t.t("share.cancel")).clicked() {
                        s.cancel.store(true, Relaxed);
                    }
                });
                ui.ctx().request_repaint_after(Duration::from_millis(200));
            }
        });
        let dropped: Vec<PathBuf> = ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() {
            e.send(dropped);
        }
        self.links(ui, t, &e, &links);

        if let Some(l) = &self.remove {
            match ui::confirm(ui.ctx(), t, "share-delete", t.tx("Apagar do Susuya?", "Delete from Susuya?"), &format!("{}\n{}", l.name, t.tx("O link para de funcionar agora, para todo mundo. O arquivo no seu PC continua.", "The link stops working now, for everyone. The file on your PC stays.")), t.t("share.delete")) {
                Some(true) => {
                    let (e, l) = (e.clone(), l.clone());
                    std::thread::spawn(move || {
                        let r = reveal(&l.token).ok_or_else(|| say!("A chave para apagar este arquivo não pôde ser aberta.", "The key to delete this file could not be opened.")).and_then(|k| Client::new().delete(&l.id, &k));
                        if r.is_ok() {
                            e.change(|d| d.links.retain(|x| x.id != l.id));
                        }
                        e.tell(r.map(|()| say!("Arquivo apagado do Susuya.", "File deleted from Susuya.")));
                    });
                    self.remove = None;
                }
                Some(false) => self.remove = None,
                None => {}
            }
        }
        if c != before {
            let rebind = c.hotkey != before.hotkey || c.region_hotkey != before.region_hotkey;
            e.change(|d| d.config = c);
            if rebind {
                std::thread::spawn(move || e.bind());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkeys_and_plans() {
        for (a, b) in [("ctrl+shift+f12", Some("Ctrl+Shift+F12")), ("shift + CONTROL + x", Some("Ctrl+Shift+X")), ("printscreen", Some("PrintScreen")), ("Num5", Some("Num5")), ("mouse4", Some("Mouse4")), ("Alt+;", Some("Alt+;")), ("F25", None), ("Ctrl", None), ("A+B", None), ("Esc", None), ("Ctrl+F1\nSET x", None), ("", None)] {
            assert_eq!(hotkey(a).as_deref(), b, "{a}");
        }
        assert_eq!(plan(2560, 1440, false, false, false), ("realesr-animevideov3-x2", 2, 2));
        assert_eq!(plan(600, 300, true, false, true), ("realesr-animevideov3-x4", 4, 4));
        assert_eq!(plan(3000, 300, true, true, true), ("realesrgan-x4plus-anime", 4, 2));
        assert_eq!((percent("98,08%"), percent("12.50%"), percent("abc"), percent("%")), (Some(98.08), Some(12.5), None, None));
        assert!(good_id("aB-9_") && !good_id("../x") && !good_id(""));
    }

    #[test]
    fn typing_keys_and_batches() {
        for k in ["A", "Shift+A", "5", ";", "Num5", "Space", "Shift+Up", "Enter"] {
            assert!(typing(k), "{k}");
        }
        for k in ["Ctrl+A", "Alt+Shift+1", "F9", "PrintScreen", "Mouse4", "NumAdd", "Shift+F2", "Win+Space"] {
            assert!(!typing(k), "{k}");
        }
        let me = std::env::current_exe().unwrap();
        let (ok, bad) = sendable(vec![me.clone(), std::env::temp_dir()]);
        assert_eq!((ok.len(), bad.len()), (1, 1));
        let (ok, bad) = sendable(vec![me; 23]);
        assert!(ok.len() == MANY && bad[0].en.contains("3 were left out"));
        assert!(sent_text(1, &[]).is_ok() && sent_text(3, &[]).unwrap().en.starts_with("3 "));
        let e = sent_text(2, &bad).unwrap_err();
        assert!(e.pt.starts_with("2 links") && e.pt.lines().count() == 2, "what went is said too");
    }

    /// The hotkeys are ready when the file is read, with no page on screen, and a damaged file says so.
    #[test]
    fn ready_without_the_page() {
        let f = std::env::temp_dir().join(format!("dh-share-keys-{}.json", std::process::id()));
        std::fs::write(&f, "{broken").unwrap();
        let e = Share::open(f.clone(), Path::new("none"), true, || {});
        let kept = f.with_extension("damaged.json");
        assert!(matches!(&lock(&e.s).msg, Some(Err(m)) if m.pt.contains("damaged.json")));
        assert_eq!(std::fs::read(&kept).unwrap(), b"{broken");
        std::fs::remove_file(kept).unwrap();
        // no hotkey is asked for, so nothing is taken from the user of this PC
        (lock(&e.s).d.config.hotkey, lock(&e.s).d.config.region_hotkey) = Default::default();
        e.bind();
        assert_eq!(lock(&e.s).keys.is_some(), sys::bundled("electron/services/DarkHub.HotkeyWatch.exe").is_some());
    }

    #[test]
    fn electron_files() {
        let dir = std::env::temp_dir().join(format!("dh-share-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("share.json"), r#"{"hotkey":"PrintScreen","folder":"D:\\P","ttl":86400,"regionMonitor":"cursor","clip":"none","unknown":1}"#).unwrap();
        std::fs::write(dir.join("susuya-history.json"), r#"[{"id":"abc","name":"x.png","size":3,"kind":"image","createdAt":1,"expiresAt":9999999999999,"deleteToken":"segredo","pageUrl":"","directUrl":""},{"id":"../a"}]"#).unwrap();
        let mut d = Saved::default();
        import(&mut d, &dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((d.config.hotkey.as_str(), d.config.region_hotkey.as_str(), d.config.ttl, d.config.region_monitor.as_str(), d.config.clip.as_str()), ("PrintScreen", "Ctrl+Shift+F11", 3600, "all", "none"));
        assert_eq!(d.links.len(), 1);
        assert_eq!(reveal(&d.links[0].token).as_deref(), Some("segredo"));
        assert!(!serde_json::to_string(&d).unwrap().contains("segredo"));
    }

    /// The protocol against a server inside the test, on 127.0.0.1: nothing goes to the real site.
    #[test]
    fn upload_to_a_local_server() {
        use std::net::TcpListener;
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let log: Arc<Mutex<Vec<(String, Vec<u8>)>>> = Default::default();
        let failed = Arc::new(AtomicBool::new(false));
        let (log2, failed2) = (log.clone(), failed.clone());
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let (log, failed) = (log2.clone(), failed2.clone());
                std::thread::spawn(move || {
                    let mut w = c.try_clone().unwrap();
                    let mut r = std::io::BufReader::new(c);
                    loop {
                        let mut head = String::new();
                        while !head.ends_with("\r\n\r\n") {
                            if r.read_line(&mut head).unwrap_or(0) == 0 {
                                return;
                            }
                        }
                        let low = head.to_lowercase();
                        assert!(!low.contains("chunked"));
                        let n = low.lines().find_map(|l| l.strip_prefix("content-length: ")).map_or(0, |n| n.trim().parse().unwrap());
                        let mut b = vec![0; n];
                        if r.read_exact(&mut b).is_err() {
                            return;
                        }
                        let first = head.lines().next().unwrap().replace(" HTTP/1.1", "");
                        lock(&log).push((if low.contains("x-delete-token: tok") { format!("{first} tok") } else { first.clone() }, b));
                        let (code, a) = match first.as_str() {
                            "GET /api/config" => (200, r#"{"maxFileSize":1000000,"ttlOptions":[3600]}"#),
                            "POST /api/uploads" => (200, r#"{"id":"up1","deleteToken":"tok","chunkSize":1000,"totalChunks":3}"#),
                            // one piece fails once
                            "PUT /api/uploads/up1/chunks/1" if !failed.swap(true, Relaxed) => (500, "{}"),
                            "POST /api/uploads/up1/complete" => (200, r#"{"id":"file1","name":"a.txt","kind":"text","expiresAt":5}"#),
                            "DELETE /api/files/gone" => (404, "{}"),
                            _ => (200, "{}"),
                        };
                        write!(w, "HTTP/1.1 {code} x\r\nContent-Length: {}\r\n\r\n{a}", a.len()).unwrap();
                    }
                });
            }
        });
        let c = Client::local(format!("http://127.0.0.1:{port}"));
        let f = std::env::temp_dir().join(format!("dh-share-{}.txt", std::process::id()));
        let data: Vec<u8> = (0..2500).map(|i| i as u8).collect();
        std::fs::write(&f, &data).unwrap();
        let (sent, no) = (AtomicU64::new(0), AtomicBool::new(false));
        let l = c.send(&f, 86400, &sent, &no).unwrap();
        assert_eq!((l.id.as_str(), l.expires_at, sent.load(Relaxed)), ("file1", 5, 2500));
        assert_eq!(l.direct(), "https://susuya.darkhub.ink/d/file1");
        assert_eq!(serde_json::from_slice::<Value>(&lock(&log)[1].1).unwrap()["ttl"], 3600, "only a time the site offers");
        let got: Vec<u8> = (0..3).flat_map(|i| lock(&log).iter().rev().find(|x| x.0.ends_with(&format!("chunks/{i}"))).unwrap().1.clone()).collect();
        assert!(got == data);
        c.delete("file1", &reveal(&l.token).unwrap()).unwrap();
        assert_eq!(lock(&log).last().unwrap().0, "DELETE /api/files/file1 tok");
        c.delete("gone", "x").unwrap();
        // cancelled: the half on the server is removed
        no.store(true, Relaxed);
        assert_eq!(c.send(&f, 3600, &sent, &no).unwrap_err(), cancelled());
        assert_eq!(lock(&log).last().unwrap().0, "DELETE /api/uploads/up1");
        std::fs::remove_file(f).unwrap();
    }
}
