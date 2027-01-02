//! Susuya (susuya.darkhub.ink): files by link, and pictures of the screen by hotkey.
//! Nothing leaves the PC without a click on send, or without the automatic sending the user turned on.
use crate::hotkey::Recorder;
use crate::picture::{From as Pic, Pictures};
use crate::print::{self, Print, Way};
use crate::{Say, lock, notify, say, shot};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Background, Cx, proc, settings, sys};
use eframe::egui::{self, Color32, FontId, Rect, RichText, Role, Sense, Ui, Vec2, WidgetInfo, pos2, vec2};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SITE: &str = "https://susuya.darkhub.ink";
/// How long "copied" and the like stay on screen.
const NEWS: Duration = Duration::from_secs(8);

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Config {
    /// The hotkeys work, with any program in front.
    watch: bool,
    /// PrintScreen, Win+Shift+S and the others of Windows open the capture of DarkHub. Up to 1.2.2 it was `replace`, off by itself and
    /// written so in every file, which says nothing about what the person wants: hence the other name.
    #[serde(rename = "printKeys")]
    replace: bool,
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
    ai_quality: String,
    ai_style: String,
}
impl Default for Config {
    fn default() -> Self {
        let s = String::from;
        Self { watch: true, replace: true, hotkey: s("Ctrl+Shift+F12"), region_hotkey: s("Ctrl+Shift+F11"), folder: crate::home().join(r"Pictures\DarkHub Screenshots"), auto_upload: false, clip: s("image"), sound: true, ttl: 3600, monitor: s("cursor"), region_monitor: s("all"), region_upscale: s("auto"), upscale_method: s("sharp"), ai_quality: s("fast"), ai_style: s("photo") }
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
/// A picture in the folder of captures; `at` in seconds since 1970.
#[derive(Clone, PartialEq, Debug)]
struct Shot {
    file: PathBuf,
    size: u64,
    at: i64,
}
#[derive(Default)]
struct State {
    d: Saved,
    sending: Vec<Sending>,
    shots: Vec<Shot>,
    /// Pictures being enhanced, and how far.
    ai: Vec<(PathBuf, f32)>,
    msg: Option<(Instant, Result<Say, Say>)>,
    keys: Option<Keys>,
    print: Option<Print>,
    taking: bool,
    /// How many pictures were taken: an older one that is still being sent leaves the clipboard to the newest.
    taken: u64,
    /// A hotkey is being recorded: pressing it must not take a picture.
    quiet: Option<Instant>,
}

impl State {
    /// The hotkeys are being watched.
    fn alive(&mut self) -> bool {
        let none = |k: &str| k.is_empty();
        let keys = self.keys.as_mut().is_some_and(|k| matches!(k.child.try_wait(), Ok(None)));
        let c = &self.d.config;
        (keys || none(&c.hotkey) && none(&c.region_hotkey)) && (!c.replace || self.print.as_ref().is_some_and(Print::alive))
    }
}

struct Share {
    s: Mutex<State>,
    file: PathBuf,
    /// One writer of the file at a time, and never with `s` held: the window needs that one in the next frame.
    disk: Mutex<()>,
    /// One change of hotkeys at a time, or two watchers would answer.
    binding: Mutex<()>,
    /// The GPU does one picture at a time.
    gpu: Mutex<()>,
    wake: Box<dyn Fn() + Send + Sync>,
    pt: bool,
    /// The file is there and another program keeps it: nothing is written over it.
    unread: bool,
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
    k.chars().count() == 1 || k.strip_prefix("Num").is_some_and(|n| n.len() == 1) || ["Space", "Enter", "Backspace", "Tab", "Delete", "Up", "Down", "Left", "Right", "Abnt/"].contains(&k)
}

/// "ctrl+shift+f6" as "Ctrl+Shift+F6"; `None` when it cannot be watched. Esc is reserved.
pub(crate) fn hotkey(s: &str) -> Option<String> {
    const MODS: [(&str, &[&str]); 4] = [("Ctrl", &["CTRL", "CONTROL"]), ("Alt", &["ALT"]), ("Shift", &["SHIFT"]), ("Win", &["WIN", "SUPER", "META"])];
    const NAMED: [&str; 28] = ["Mouse4", "Mouse5", "MouseMiddle", "Space", "Tab", "Enter", "Backspace", "Insert", "Delete", "Home", "End", "PageUp", "PageDown", "Up", "Down", "Left", "Right", "CapsLock", "ScrollLock", "Pause", "PrintScreen", "NumAdd", "NumSub", "NumMult", "NumDiv", "NumDec", "Num.", "Abnt/"];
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
fn held() -> Say {
    say!("Outro programa está usando o arquivo com os ajustes e os links do Susuya. Para não apagar nada, o que mudar agora não fica salvo. Abra o DarkHub de novo.", "Another program is using the file with the Susuya settings and links. So that nothing is erased, what you change now is not saved. Open DarkHub again.")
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
/// A file waiting for the click on send.
#[derive(Clone, PartialEq, Debug)]
struct Chosen {
    file: PathBuf,
    size: u64,
}
/// The files that can be sent, and why the rest stays. Reads the disk: not for the thread of the window.
fn stage(new: Vec<PathBuf>) -> (Vec<Chosen>, Vec<Say>) {
    let (mut l, mut bad, mut folders) = (vec![], vec![], 0);
    for f in new {
        match f.metadata() {
            Ok(m) if m.is_dir() => folders += 1,
            Ok(m) => l.push(Chosen { file: f, size: m.len() }),
            Err(e) => {
                let n = f.file_name().unwrap_or_default().to_string_lossy();
                bad.push(say!("{} não pôde ser lido: {}", "{} could not be read: {}", n, e));
            }
        }
    }
    if folders > 0 {
        bad.push(say!("Pastas não são enviadas ({}). Compacte em .zip e envie o arquivo.", "Folders are not sent ({}). Zip them and send the file.", folders));
    }
    (l, bad)
}
/// Puts them after the ones that are there now: some may have been removed or sent while the new ones were looked at.
fn join(l: &mut Vec<Chosen>, new: Vec<Chosen>) -> Option<Say> {
    for f in new {
        if !l.iter().any(|x| x.file == f.file) {
            l.push(f);
        }
    }
    let out = l.len().saturating_sub(MANY);
    l.truncate(MANY);
    (out > 0).then(|| say!("São no máximo {} arquivos de cada vez; {} ficaram de fora.", "At most {} files at a time; {} were left out.", MANY, out))
}
fn stopped(left: usize) -> Say {
    if left == 1 { cancelled() } else { say!("Envio cancelado: {} arquivos não foram enviados.", "Upload cancelled: {} files were not sent.", left) }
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
/// Model, what it multiplies by, and the size to keep. Small pictures come out at 4x, whole screens at 2x.
fn plan(w: u32, h: u32, max: bool, anime: bool) -> (&'static str, u32, u32) {
    let long = w.max(h);
    let out = if long <= 1200 { 4 } else { 2 };
    match (max, out) {
        (true, _) => (if anime { "realesrgan-x4plus-anime" } else { "realesrgan-x4plus" }, 4, out),
        (_, 4) => ("realesr-animevideov3-x4", 4, 4),
        _ => ("realesr-animevideov3-x2", 2, 2),
    }
}
/// End of the name of a picture that the AI is still making.
const HALF: &str = "_ultra.tmp.png";
/// The picture the AI made becomes `end`, in another size when asked. What cannot be used does not stay in the folder.
fn settle(tmp: &Path, end: &Path, size: Option<(u32, u32)>) -> Result<image::RgbaImage, Say> {
    let go = || -> Result<image::RgbaImage, Say> {
        let bad = |e: image::ImageError| Say::from(e.to_string());
        let mut i = image::open(tmp).map_err(bad)?.to_rgba8();
        if shot::black(&i) {
            return Err(say!("A IA devolveu uma imagem preta, que foi descartada. O print original continua na pasta.", "The AI gave back a black picture, which was thrown away. The original screenshot is still in the folder."));
        }
        if let Some((w, h)) = size {
            i = image::imageops::resize(&i, w, h, image::imageops::FilterType::Lanczos3);
            i.save(tmp).map_err(bad)?;
        }
        std::fs::rename(tmp, end)?;
        Ok(i)
    };
    go().inspect_err(|_| _ = std::fs::remove_file(tmp))
}
fn percent(line: &str) -> Option<f32> {
    let end = line.find('%')?;
    let start = line[..end].rfind(|c: char| !c.is_ascii_digit() && c != '.' && c != ',').map_or(0, |i| i + 1);
    line[start..end].replace(',', ".").parse().ok().map(|p: f32| p.min(100.0))
}

impl Share {
    fn open(file: PathBuf, electron: &Path, pt: bool, wake: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        let (mut msg, mut unread) = (None, false);
        let mut d = match settings::read(&file) {
            Ok(Some(b)) => serde_json::from_slice::<Saved>(&b).unwrap_or_else(|_| {
                let kept = file.with_extension("damaged.json");
                unread = std::fs::rename(&file, &kept).is_err(); // kept to be looked at
                msg = Some((Instant::now(), Err(say!("Os ajustes e os links do Susuya estavam danificados e voltaram ao padrão. O arquivo antigo ficou em {}", "The Susuya settings and links were damaged and are back to the defaults. The old file is in {}", kept.display()))));
                Saved { imported: true, ..Default::default() }
            }),
            Ok(None) => Saved::default(),
            Err(_) => {
                unread = true;
                msg = Some((Instant::now(), Err(held())));
                Saved { imported: true, ..Default::default() }
            }
        };
        if !d.imported {
            import(&mut d, electron);
            d.imported = true;
        }
        let me = Arc::new(Self { s: Mutex::new(State { d, msg, ..Default::default() }), file, disk: Mutex::new(()), binding: Mutex::new(()), gpu: Mutex::new(()), wake: Box::new(wake), pt, unread });
        me.look();
        me
    }
    fn say<'a>(&self, s: &'a Say) -> &'a str {
        if self.pt { &s.pt } else { &s.en }
    }
    fn tell(&self, m: Result<Say, Say>) {
        lock(&self.s).msg = Some((Instant::now(), m));
        (self.wake)();
    }
    /// Counts at once, and is written by another thread.
    fn change(self: &Arc<Self>, f: impl FnOnce(&mut Saved)) {
        f(&mut lock(&self.s).d);
        let me = self.clone();
        std::thread::spawn(move || me.write());
    }
    /// Writes what there is now, whoever changed it.
    fn write(&self) {
        if self.unread {
            return self.tell(Err(held())); // the links are in there, with what deletes them
        }
        let _one = lock(&self.disk);
        let json = serde_json::to_vec_pretty(&lock(&self.s).d).expect("plain data");
        if let Err(e) = settings::write_atomic(&self.file, &json) {
            self.tell(Err(say!("Não foi possível salvar: {}", "Could not save: {}", e)));
        }
    }
    /// Other settings, and what follows from them.
    fn set(self: &Arc<Self>, c: Config) {
        let was = std::mem::replace(&mut lock(&self.s).d.config, c.clone());
        self.change(|_| {});
        let me = self.clone();
        if (&c.hotkey, &c.region_hotkey, c.watch, c.replace) != (&was.hotkey, &was.region_hotkey, was.watch, was.replace) {
            std::thread::spawn(move || me.bind());
        }
        if c.folder != was.folder {
            let me = self.clone();
            std::thread::spawn(move || me.look());
        }
    }
    /// Reads the folder of pictures again.
    fn look(&self) {
        let dir = lock(&self.s).d.config.folder.clone();
        let mut l: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("png")) && !e.file_name().to_string_lossy().ends_with(HALF)).filter_map(|e| {
            let m = e.metadata().ok()?;
            Some(Shot { file: e.path(), size: m.len(), at: chrono::DateTime::<chrono::Utc>::from(m.modified().ok()?).timestamp() })
        }).collect();
        l.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.file.cmp(&a.file)));
        l.truncate(12);
        lock(&self.s).shots = l;
        (self.wake)();
    }

    fn bind(self: &Arc<Self>) {
        let _one = lock(&self.binding);
        let (old, c) = {
            let mut s = lock(&self.s);
            s.print = None;
            (s.keys.take(), s.d.config.clone())
        };
        if c.watch && c.replace {
            let (tell, told) = std::sync::mpsc::channel();
            let me = Arc::downgrade(self);
            std::thread::spawn(move || {
                for w in told {
                    let Some(me) = me.upgrade() else { return };
                    me.take(w, false);
                }
            });
            let p = Print::new([&c.region_hotkey, &c.hotkey].map(|k| hotkey(k).unwrap_or_default()), move |w| _ = tell.send(w));
            lock(&self.s).print = Some(p);
        }
        drop(old); // it waits for the program to end, so not with the lock
        if !c.watch || c.hotkey.is_empty() && c.region_hotkey.is_empty() {
            return (self.wake)();
        }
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
                        me.take(if v["id"] == "shotRegion" { Way::Region } else { Way::Screen }, false);
                    }
                }
            });
            Some(Keys { child, _group: group })
        };
        let k = go();
        lock(&self.s).keys = k;
        (self.wake)();
    }

    /// `click`: asked for on the page of DarkHub, which then stays out of the picture.
    fn take(self: &Arc<Self>, way: Way, click: bool) {
        // the hotkey pressed twice opens one selection only
        if std::mem::replace(&mut lock(&self.s).taking, true) {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let r = me.picture(way, click);
            (me.wake)();
            if let Err(e) = r {
                notify("DarkHub", me.say(&e));
                me.tell(Err(e));
            }
        });
    }
    fn picture(self: &Arc<Self>, way: Way, click: bool) -> Result<(), Say> {
        // the window to choose an area would take the game out of its own screen: all of it is taken
        let way = if way == Way::Region && shot::exclusive() { Way::Window } else { way };
        let region = way == Way::Region;
        let c = lock(&self.s).d.config.clone();
        let i = shot::take(match way {
            Way::Region => &c.region_monitor,
            Way::Screen => &c.monitor,
            Way::Window => shot::WINDOW,
        }, region, if click { sys::window() } else { 0 });
        // the next one does not wait for the AI nor for the upload of this one
        let turn = {
            let mut s = lock(&self.s);
            s.taking = false;
            s.taken += u64::from(matches!(i, Ok(Some(_))));
            s.taken
        };
        (self.wake)();
        let Some(i) = i? else { return Ok(()) };
        if !region && shot::black(&i) {
            return Err(say!("O print saiu todo preto e não foi salvo. Alguns jogos em tela cheia exclusiva e vídeos protegidos não deixam copiar a tela. No jogo, use a tela cheia sem bordas.", "The screenshot came out all black and was not saved. Some games in exclusive full screen and protected videos do not let the screen be copied. In the game, use borderless full screen."));
        }
        if c.sound {
            std::thread::spawn(shot::shutter);
        }
        let n = if region { shot::factor(i.width(), i.height(), &c.region_upscale) } else { 1 };
        let i = shot::enlarge(i, n, c.upscale_method == "smooth");
        let f = shot::save(&c.folder, &i)?;
        let copies = matches!(c.clip.as_str(), "image" | "both") || c.clip == "link" && !c.auto_upload;
        // the picture is saved by now: a busy clipboard is said at the end, and stops nothing
        let lost = copies.then(|| shot::clipboard(Some(&i), None)).and_then(Result::err);
        let uncopied = |e: &Say| Say::new(format!("O print foi salvo, mas não foi copiado: {}", e.pt), format!("The screenshot was saved, but not copied: {}", e.en));
        let (w, h) = i.dimensions();
        let name = f.file_name().expect("has a name").to_string_lossy().into_owned();
        self.look();
        if c.auto_upload {
            return self.post(&f, &i, &c, turn, lost);
        }
        if let Some(e) = &lost {
            return Err(uncopied(e));
        }
        self.tell(Ok(say!("Print {}x{} salvo.", "Screenshot {}x{} saved.", w, h)));
        notify(self.say(&say!("Print salvo", "Screenshot saved")), &format!("{w}x{h}  {name}"));
        Ok(())
    }
    /// Sends a picture that was just taken and puts the link where the user chose. `turn`: which picture it is. `lost`: why it was
    /// not copied before.
    fn post(self: &Arc<Self>, f: &Path, i: &image::RgbaImage, c: &Config, turn: u64, lost: Option<Say>) -> Result<(), Say> {
        let l = self.upload(f)?;
        let clip = if lock(&self.s).taken == turn { c.clip.as_str() } else { "" };
        let lost = match clip {
            "link" => shot::clipboard(None, Some(&l.direct())).err(),
            "both" => shot::clipboard(Some(i), Some(&l.direct())).err(),
            _ => lost,
        };
        if let Some(e) = lost {
            return Err(Say::new(format!("O print foi enviado e o link está na lista do Susuya, mas não foi copiado: {}", e.pt), format!("The screenshot was sent and the link is in the Susuya list, but it was not copied: {}", e.en)));
        }
        let copied = matches!(clip, "link" | "both");
        let m = if copied { say!("Print enviado ao Susuya; link copiado.", "Screenshot sent to Susuya; link copied.") } else { say!("Print enviado ao Susuya.", "Screenshot sent to Susuya.") };
        notify("DarkHub", self.say(&m));
        self.tell(Ok(m));
        Ok(())
    }

    fn upload(self: &Arc<Self>, f: &Path) -> Result<Link, Say> {
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Relaxed);
        let _busy = proc::Busy::long("o envio de arquivos ao Susuya", "the upload of files to Susuya");
        let (sent, cancel) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)));
        let ttl = {
            let mut s = lock(&self.s);
            s.sending.push(Sending { n, name: f.file_name().unwrap_or_default().to_string_lossy().into(), sent: sent.clone(), total: f.metadata().map_or(1, |m| m.len()), cancel: cancel.clone() });
            s.d.config.ttl
        };
        (self.wake)();
        let r = Client::new().send(f, ttl, &sent, &cancel).map_err(|e| if cancel.load(Relaxed) { cancelled() } else { e });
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
            let (mut links, mut bad) = (vec![], vec![]);
            for (n, f) in files.iter().enumerate() {
                match me.upload(f) {
                    Ok(l) => links.push(l.direct()),
                    // the rest of the batch is not on the screen, so whoever cancels means all of it
                    Err(e) if e == cancelled() => {
                        bad.push(stopped(files.len() - n));
                        break;
                    }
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

    /// Only when the person asks for it: it takes the whole graphics card for seconds, also away from a game.
    fn enhance(&self, f: &Path) -> Result<(PathBuf, image::RgbaImage), Say> {
        let exe = upscaler().ok_or_else(|| say!("O aprimorador por IA não está instalado nesta cópia do DarkHub.", "The AI enhancer is not installed in this copy of DarkHub."))?;
        let c = lock(&self.s).d.config.clone();
        lock(&self.s).ai.push((f.into(), 0.0));
        (self.wake)();
        let _one = lock(&self.gpu);
        let plain = std::env::temp_dir().join(format!("darkhub-ai-{}.png", std::process::id()));
        let go = || -> Result<(PathBuf, image::RgbaImage), Say> {
            let bad = |e: image::ImageError| Say::from(e.to_string());
            // without transparency: with it the program loses the graphics card (RTX 5060: "vkQueueSubmit failed -4"), the screen
            // freezes and the picture comes out black
            let i = image::open(f).map_err(bad)?.to_rgb8();
            let (w, h) = i.dimensions();
            let (model, scale, out) = plan(w, h, c.ai_quality == "max", c.ai_style == "anime");
            let stem = f.file_stem().unwrap_or_default().to_string_lossy();
            let (tmp, end) = (f.with_file_name(format!("{stem}{HALF}")), f.with_file_name(format!("{stem}_ultra.png")));
            i.save(&plain).map_err(bad)?;
            let mut cmd = proc::hidden(&exe);
            std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000 | 0x4000); // hidden, and the game keeps the processor
            cmd.current_dir(exe.parent().expect("has a folder")).arg("-i").arg(&plain).arg("-o").arg(&tmp).args(["-n", model, "-s", &scale.to_string(), "-f", "png", "-m"]).arg(exe.with_file_name("models"));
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
            // it says that it went well even when the card refused the work
            if !ok || !tmp.is_file() || tail.contains("failed") {
                _ = std::fs::remove_file(&tmp);
                return Err(say!("A IA não terminou a imagem: {}", "The AI did not finish the picture: {}", tail));
            }
            let i = settle(&tmp, &end, (out != scale).then_some((w * out, h * out)))?;
            Ok((end, i))
        };
        let r = go();
        _ = std::fs::remove_file(&plain);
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
    /// The folder of captures was read again since the page opened.
    looked: bool,
    rec: Recorder,
    pics: Pictures,
    pick: ui::Ask<Vec<PathBuf>>,
    folder: ui::Ask<PathBuf>,
    /// Chosen or dropped, and still being looked at.
    fresh: Vec<PathBuf>,
    stage: Job<(Vec<Chosen>, Vec<Say>)>,
    /// Waiting for a click on send.
    files: Vec<Chosen>,
    left_out: Vec<Say>,
    options: bool,
    qr: Option<Link>,
    remove: Option<Link>,
}

/// A big thing to click: the icon over its name.
fn big(ui: &mut Ui, icon: &'static str, title: &str, line: &str) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 130.0), Sense::click());
    let enabled = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, format!("{title}. {line}")));
    if ui.is_rect_visible(r) {
        let tint = ui::here(ui.ctx()).tint;
        let hot = ui::surface(ui, r, &resp, tint, false);
        ui::glyph_at(ui, icon, tint, Rect::from_center_size(pos2(r.center().x, r.top() + 46.0), Vec2::splat(56.0)), hot);
        let mut y = r.top() + 82.0;
        for (s, font, c) in [(title, theme::semibold(14.0), P.strong), (line, FontId::proportional(12.0), ui::quiet(hot))] {
            let g = ui::text_in(ui, s, font, c, r.width() - 20.0, 1);
            let tall = g.size().y;
            ui.painter().galley(pos2(r.center().x - g.size().x / 2.0, y), g, c);
            y += tall + 2.0;
        }
    }
    resp
}
/// Icon and colour of a file, by what the site or its name says it is.
fn look(kind: &str) -> (&'static str, Color32) {
    match kind {
        "image" => ("FileImage", P.teal),
        "video" => ("Film", P.violet),
        "audio" => ("Music", P.rose),
        "text" => ("FileText", P.sky),
        "archive" => ("FileArchive", P.peach),
        _ => ("File", P.soft),
    }
}
fn look_of(name: &str) -> (&'static str, Color32) {
    let m = mime(name);
    look(if m.contains("zip") || m.contains("rar") || m.contains("7z") { "archive" } else if m.contains("json") || m.contains("pdf") { "text" } else { m.split('/').next().unwrap_or_default() })
}
fn list(ui: &mut Ui, id: &str, value: &mut String, items: &[(&str, &str)]) {
    let now = items.iter().find(|x| x.0 == value).map_or("--", |x| x.1).to_string();
    ui::combo(id).selected_text(now).width(220.0).show_ui(ui, |ui| {
        for (k, n) in items {
            ui::choice(ui, value, k.to_string(), *n);
        }
    });
}
/// Today only the hour is needed.
fn moment(t: &I18n, at: i64, today: chrono::NaiveDate) -> String {
    let Some(d) = chrono::DateTime::from_timestamp(at, 0).map(|d| d.with_timezone(&chrono::Local)) else { return "--".into() };
    let hour = d.format("%H:%M");
    if d.date_naive() == today { hour.to_string() } else { format!("{} {hour}", d.format(t.tx("%d/%m", "%b %d"))) }
}
fn left(t: &I18n, l: &Link, now: i64) -> (String, Color32) {
    let min = ((l.expires_at - now) / 60_000).max(1);
    let s = if min >= 60 { t.t("share.expiresH").replace("{n}", &(min / 60).to_string()) } else { t.t("share.expiresM").replace("{n}", &min.to_string()) };
    (s, if min <= 15 { P.warn } else { P.soft })
}

impl Page {
    fn open(&mut self, ctx: &egui::Context) {
        let c = ctx.clone();
        let pt = crate::lang() == dh_core::i18n::Lang::Pt;
        let bind = std::mem::take(&mut self.bind);
        self.load.start(ctx, move || {
            let e = Share::open(settings::data_dir().join("share.json"), &settings::electron_dir(), pt, move || c.request_repaint_of(egui::ViewportId::ROOT));
            // here and not in `show`: the hotkeys work before this page is ever opened
            if bind {
                e.bind();
            }
            e
        });
    }

    /// The two ways of taking a picture, with their hotkeys.
    fn capture(&mut self, ui: &mut Ui, t: &I18n, e: &Arc<Share>, c: &mut Config, taking: bool, keys: bool) -> f32 {
        ui::card(ui, |ui| {
            ui::section(ui, t.tx("Capturar a tela", "Capture the screen"));
            ui.add_space(2.0);
            ui::grid(ui, 170.0, 2, |ui, n| {
                let (icon, title, line, label) = if n == 0 { ("ScreenRegion", t.t("share.captureRegion"), t.tx("arraste sobre a tela", "drag over the screen"), "share.regionHotkey") } else { ("Monitor", t.t("share.captureNow"), t.tx("na resolução real", "in its real resolution"), "share.hotkey") };
                if ui.add_enabled_ui(!taking, |ui| big(ui, icon, title, line)).inner.clicked() {
                    e.take(if n == 0 { Way::Region } else { Way::Screen }, true);
                }
                let (now, other) = if n == 0 { (&mut c.region_hotkey, &c.hotkey) } else { (&mut c.hotkey, &c.region_hotkey) };
                if let Some(k) = self.rec.field(ui, t, n, t.t(label), now) {
                    if !k.is_empty() && k == *other {
                        e.tell(Err(say!("Esse atalho já é do outro print.", "The other screenshot already uses that hotkey.")));
                    } else if typing(&k) {
                        e.tell(Err(say!("{} sozinho dispararia enquanto você digita. Junte Ctrl, Alt ou Win, ou use uma tecla F.", "{} alone would go off while you type. Add Ctrl, Alt or Win, or use an F key.", k)));
                    } else {
                        *now = k;
                    }
                }
            });
            if self.rec.on() {
                lock(&e.s).quiet = Some(Instant::now() + Duration::from_millis(500));
                print::quiet(500);
            }
            if c.watch && !keys {
                ui.horizontal(|ui| {
                    ui::icon(ui, "AlertTriangle", 15.0, P.warn);
                    ui.label(RichText::new(t.tx("Os atalhos estão parados.", "The hotkeys stopped.")).color(P.warn));
                    if ui::small(ui, t.tx("Religar", "Turn back on")).clicked() {
                        let e = e.clone();
                        std::thread::spawn(move || {
                            e.bind();
                            if lock(&e.s).keys.is_none() {
                                e.tell(Err(say!("O vigia de atalhos do DarkHub não abriu. Um antivírus pode ter bloqueado; reinstalar o DarkHub traz o arquivo de volta.", "The DarkHub hotkey watcher did not open. An antivirus may have blocked it; reinstalling DarkHub brings the file back.")));
                            }
                            (e.wake)();
                        });
                    }
                });
            }
            ui.add_space(6.0);
            let name = t.tx("Usar no lugar do print do Windows", "Use in place of the screenshot of Windows");
            let mut on = c.replace && c.watch;
            if ui::setting(ui, "Camera", name, t.tx("PrintScreen e Win+Shift+S: área. Win+PrintScreen: tela. Alt+PrintScreen: janela em uso. Com o DarkHub fechado, volta o do Windows.", "PrintScreen and Win+Shift+S: area. Win+PrintScreen: screen. Alt+PrintScreen: window in use. With DarkHub closed, the one of Windows is back."), |ui| ui::switch(ui, &mut on, name)).changed() {
                // without the hotkeys on there is nobody to hear them
                (c.replace, c.watch) = (on, c.watch || on);
            }
            ui.add_space(6.0);
            ui::setting(ui, "Upload", t.tx("Enviar cada captura sozinho", "Send every capture by itself"), t.tx("Vai para o Susuya na hora. Quem tiver o link pode abrir.", "Goes to Susuya at once. Whoever has the link can open it."), |ui| {
                if ui::switch(ui, &mut c.auto_upload, t.t("share.autoUpload")).changed() {
                    c.clip = match (c.auto_upload, c.clip.as_str()) {
                        (_, "none") => "none",
                        (true, _) => "link",
                        (false, _) => "image",
                    }.into();
                }
            });
            ui.min_rect().height()
        })
    }

    /// Files to a link: chosen or dropped, then sent with one click.
    /// `tall`: as the card beside it.
    fn send(&mut self, ui: &mut Ui, t: &I18n, e: &Arc<Share>, c: &mut Config, tall: f32) {
        ui::card(ui, |ui| {
            ui.set_min_height(tall);
            ui::section(ui, t.tx("Enviar arquivos", "Send files"));
            ui.add_space(2.0);
            let none = self.files.is_empty() && self.fresh.is_empty() && !self.stage.running();
            if none {
                if ui::drop_zone(ui, "UploadCloud", t.tx("Solte arquivos aqui", "Drop files here"), t.tx("ou clique para escolher", "or click to choose")).clicked() {
                    self.choose(ui.ctx());
                }
            } else {
                self.chosen(ui, t);
            }
            for m in &self.left_out {
                ui.label(RichText::new(m.of(t)).size(12.0).color(P.warn));
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let total: u64 = self.files.iter().map(|f| f.size).sum();
                if !none {
                    ui::at_right(ui, |ui| {
                        let what = if self.files.len() == 1 { t.tx("Enviar", "Send").to_string() } else { format!("{} ({})", t.tx("Enviar", "Send"), self.files.len()) };
                        if ui::go(ui, "Upload", &what, !self.files.is_empty()).on_hover_text(t.bytes(total as f64)).clicked() {
                            e.send(std::mem::take(&mut self.files).into_iter().map(|f| f.file).collect());
                            self.left_out.clear();
                        }
                        if ui::icon_button(ui, "Plus", t.tx("Escolher mais arquivos", "Choose more files")).clicked() {
                            self.choose(ui.ctx());
                        }
                    });
                }
                ui::icon(ui, "Clock", 14.0, P.muted);
                ui.label(RichText::new(t.tx("O link vale", "The link lasts")).size(12.5).color(P.soft));
                ui.spacing_mut().item_spacing.x = 5.0;
                for h in [1, 6, 24] {
                    ui::choice(ui, &mut c.ttl, h * 3600, format!("{h} h"));
                }
            });
            ui::help(ui, t.tx("Vão para susuya.darkhub.ink. Quem tiver o link pode baixar.", "They go to susuya.darkhub.ink. Whoever has the link can download."));
        });
    }
    fn choose(&mut self, ctx: &egui::Context) {
        self.pick.open(ctx, |d| d.pick_files());
    }
    fn chosen(&mut self, ui: &mut Ui, t: &I18n) {
        let mut out = None;
        egui::ScrollArea::vertical().max_height(148.0).show(ui, |ui| {
            for (n, f) in self.files.iter().enumerate() {
                let name = f.file.file_name().unwrap_or_default().to_string_lossy();
                ui.horizontal(|ui| {
                    ui.set_height(32.0);
                    ui::at_right(ui, |ui| {
                        if ui::icon_button(ui, "X", &format!("{} {name}", t.tx("Tirar", "Remove"))).clicked() {
                            out = Some(n);
                        }
                        ui.label(RichText::new(t.bytes(f.size as f64)).font(theme::mono(11.5)).color(P.muted));
                    });
                    let (icon, tint) = look_of(&name);
                    ui::icon(ui, icon, 17.0, tint);
                    ui::lines(ui, &name, "");
                });
            }
            if self.stage.running() {
                ui::skeleton(ui, vec2(ui.available_width(), 28.0));
            }
        });
        if let Some(n) = out {
            self.files.remove(n);
            self.left_out.clear();
        }
    }

    fn sending(&self, ui: &mut Ui, t: &I18n, e: &Share) {
        let s = lock(&e.s);
        if s.sending.is_empty() {
            return;
        }
        ui::card(ui, |ui| {
            for s in &s.sending {
                let sent = s.sent.load(Relaxed);
                ui.horizontal(|ui| {
                    ui::at_right(ui, |ui| {
                        if ui::act(ui, "X", t.t("share.cancel"), true).clicked() {
                            s.cancel.store(true, Relaxed);
                        }
                        ui.label(RichText::new(format!("{}%", t.num((sent * 100 / s.total.max(1)).min(100) as f64, 0))).font(theme::mono(17.0)).color(P.strong));
                    });
                    ui::glyph(ui, "Upload", ui::here(ui.ctx()).tint, 36.0);
                    ui::lines(ui, &s.name, &format!("{} {} {}", t.bytes(sent as f64), t.tx("de", "of"), t.bytes(s.total as f64)));
                });
                let wide = ui.available_width();
                ui::bar(ui, sent as f32 / s.total.max(1) as f32, P.corona, wide);
            }
        });
        ui.ctx().request_repaint_after(Duration::from_millis(250));
    }

    fn links(&mut self, ui: &mut Ui, t: &I18n, e: &Arc<Share>, links: &[Link]) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui::section(ui, t.t("share.recent"));
            ui::badge(ui, &links.len().to_string(), P.soft);
        });
        let now = now();
        ui::card(ui, |ui| for l in links {
            let (icon, tint) = look(&l.kind);
            let r = ui::row(ui, &l.id, &format!("{}: {}", t.tx("Copiar o link", "Copy the link"), l.name), false, 58.0, |ui| {
                ui::at_right(ui, |ui| {
                    let more = ui::icon_button(ui, "MoreVertical", &format!("{}: {}", t.tx("Mais ações", "More actions"), l.name));
                    egui::Popup::menu(&more).show(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        if crate::menu_item(ui, "ExternalLink", t.tx("Abrir a página", "Open the page"), true) {
                            sys::open_url(&l.page());
                        }
                        if crate::menu_item(ui, "Link2", t.tx("Copiar o link da página", "Copy the link of the page"), true) {
                            ui.ctx().copy_text(l.page());
                            e.tell(Ok(t.t("share.pageCopied").to_string().into()));
                        }
                        if crate::menu_item(ui, "Trash2", t.tx("Apagar do Susuya", "Delete from Susuya"), !l.token.is_empty()) {
                            self.remove = Some(l.clone());
                        }
                    });
                    if ui::icon_button(ui, "QrCode", &format!("QR code: {}", l.name)).clicked() {
                        self.qr = Some(l.clone());
                    }
                    ui::icon(ui, "Copy", 15.0, P.soft);
                    let (s, c) = left(t, l, now);
                    ui::badge(ui, &s, c);
                });
                if l.kind == "image" {
                    self.pics.show(ui, Some(Pic::Web(format!("{SITE}/r/{}", l.id))), 40.0, icon);
                } else {
                    ui::glyph(ui, icon, tint, 40.0);
                }
                ui.add_space(4.0);
                ui::lines(ui, &l.name, &t.bytes(l.size as f64));
            });
            if r.on_hover_text(t.tx("Clique para copiar o link", "Click to copy the link")).clicked() {
                ui.ctx().copy_text(l.direct());
                e.tell(Ok(t.t("share.linkCopied").to_string().into()));
            }
        });
        ui.ctx().request_repaint_after(Duration::from_secs(60));
    }

    fn shots(&mut self, ui: &mut Ui, t: &I18n, e: &Arc<Share>, c: &Config, shots: &[Shot], ai: &[(PathBuf, f32)]) {
        ui.add_space(6.0);
        ui::section(ui, t.tx("Últimas capturas", "Latest captures"));
        if shots.is_empty() {
            return ui::card(ui, |ui| ui::empty(ui, "Camera", t.t("share.noShots"), t.tx("Use o atalho em qualquer programa ou jogo. A imagem fica no PC até você enviar.", "Use the hotkey in any program or game. The picture stays on the PC until you send it."), |ui| if !c.region_hotkey.is_empty() {
                ui::keys(ui, &dh_core::keyname::shown(&c.region_hotkey));
            }));
        }
        let today = chrono::Local::now().date_naive();
        let better = self.screens.as_ref().is_some_and(|s| s.1);
        let mut what = None;
        ui::grid(ui, 210.0, shots.len(), |ui, n| {
            let s = &shots[n];
            let name = s.file.file_name().unwrap_or_default().to_string_lossy();
            let wide = ui.available_width();
            let (r, resp) = ui.allocate_exact_size(vec2(wide, (wide * 9.0 / 16.0).round() + 42.0), Sense::click());
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{} {name}", t.t("share.open"))));
            if !ui.is_rect_visible(r) {
                return;
            }
            ui::surface(ui, r, &resp, ui::here(ui.ctx()).tint, false);
            let (at, foot) = r.shrink(5.0).split_top_bottom_at_y(r.bottom() - 38.0);
            self.pics.paint(ui, at, Some(Pic::Shot(s.file.clone())), "FileImage");
            let doing = ai.iter().find(|a| a.0 == s.file);
            if let Some(a) = doing {
                let b = Rect::from_min_max(pos2(at.left(), at.bottom() - 4.0), at.max);
                ui.painter().rect_filled(b, 2.0, P.line);
                ui.painter().rect_filled(b.with_max_x(b.left() + b.width() * a.1 / 100.0), 2.0, P.corona);
            }
            let done = name.ends_with("_ultra.png");
            ui.scope_builder(egui::UiBuilder::new().max_rect(foot.shrink2(vec2(5.0, 2.0))).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
                ui::at_right(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    if ui::icon_button(ui, "Upload", &format!("{}: {name}", t.tx("Enviar ao Susuya e copiar o link", "Send to Susuya and copy the link"))).clicked() {
                        what = Some((n, Do::Send));
                    }
                    if doing.is_some() {
                        ui::spinner(ui);
                    } else if better && !done && ui::icon_button(ui, "Sparkles", &format!("{}: {name}", t.t("share.aiEnhanceOne"))).clicked() {
                        what = Some((n, Do::Enhance));
                    }
                });
                if done {
                    ui::badge(ui, t.tx("IA", "AI"), P.violet);
                }
                ui.add(egui::Label::new(RichText::new(moment(t, s.at, today)).size(12.5).color(P.soft)).truncate());
            });
            if resp.clicked() {
                what = Some((n, Do::Open));
            }
            let resp = resp.on_hover_text(format!("{name}\n{}", t.bytes(s.size as f64)));
            resp.context_menu(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                if crate::menu_item(ui, "Eye", t.t("share.open"), true) {
                    what = Some((n, Do::Open));
                }
                if crate::menu_item(ui, "FolderOpen", t.t("downloads.showInFolder"), true) {
                    sys::show_in_folder(&s.file);
                }
            });
        });
        let Some((n, what)) = what else { return };
        let (e, f) = (e.clone(), shots[n].file.clone());
        match what {
            Do::Open => _ = sys::open_path(&f),
            Do::Send => e.send(vec![f]),
            Do::Enhance => _ = std::thread::spawn(move || {
                let r = e.enhance(&f);
                e.tell(r.map(|(_, i)| say!("Aprimorado: {}x{}", "Enhanced: {}x{}", i.width(), i.height())));
            }),
        }
    }

    fn options(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config) {
        let (screens, ai) = self.screens.clone().unwrap_or_default();
        if let Some(d) = self.folder.poll() {
            c.folder = d;
        }
        let mut all: Vec<(String, String)> = vec![("cursor".into(), t.t("share.monitor.cursor").into()), ("primary".into(), t.t("share.monitor.primary").into()), ("all".into(), t.t("share.monitor.all").into())];
        all.extend(screens.iter().enumerate().map(|(i, d)| (d.key.clone(), format!("{}. {}  {}x{}", i + 1, d.name, d.at.right - d.at.left, d.at.bottom - d.at.top))));
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui::at_right(ui, |ui| if ui::icon_button(ui, "X", t.tx("Fechar os ajustes", "Close the settings")).clicked() {
                    self.options = false;
                });
                ui::section(ui, t.tx("Ajustes da captura", "Capture settings"));
            });
            ui.spacing_mut().item_spacing.y = 12.0;
            ui::setting(ui, "Keyboard", t.tx("Atalhos em qualquer programa", "Hotkeys in any program"), t.tx("Funcionam com o DarkHub só perto do relógio. O jogo em primeiro plano continua recebendo a tecla.", "They work with DarkHub only near the clock. The game in front still gets the key."), |ui| ui::switch(ui, &mut c.watch, t.tx("Atalhos em qualquer programa", "Hotkeys in any program")));
            let mut clip = vec![("image", t.t("share.clip.image")), ("none", t.t("share.clip.none"))];
            if c.auto_upload {
                clip.extend([("link", t.t("share.clip.link")), ("both", t.t("share.clip.both"))]);
            }
            ui::setting(ui, "Clipboard", t.t("share.clip"), if c.clip == "both" { t.t("share.clip.bothHelp") } else { "" }, |ui| list(ui, "share-clip", &mut c.clip, &clip));
            for (icon, label, v) in [("Monitor", "share.monitor", &mut c.monitor), ("ScreenRegion", "share.regionMonitor", &mut c.region_monitor)] {
                let mut l: Vec<(&str, &str)> = all.iter().map(|x| (x.0.as_str(), x.1.as_str())).collect();
                let old = v.clone();
                if !l.iter().any(|x| x.0 == old) {
                    l.push((&old, t.t("share.monitor.gone")));
                }
                ui::setting(ui, icon, t.t(label), "", |ui| list(ui, label, v, &l));
            }
            ui::setting(ui, "FolderOpen", t.tx("Pasta das capturas", "Folder of the captures"), &c.folder.display().to_string(), |ui| if ui::act(ui, "FolderOpen", t.t("downloads.choose"), !self.folder.running()).clicked() {
                self.folder.open(ui.ctx(), |d| d.pick_folder());
            });
            ui::setting(ui, "Volume", t.t("share.sound"), "", |ui| ui::switch(ui, &mut c.sound, t.t("share.sound")));
            if ai {
                ui::setting(ui, "Sparkles", t.t("share.aiStyle"), t.tx("Para o botão Aprimorar com IA das últimas capturas. Usa a placa de vídeo por alguns segundos, só quando você pede.", "For the Enhance with AI button of the latest captures. It uses the graphics card for a few seconds, only when you ask."), |ui| list(ui, "share-style", &mut c.ai_style, &[("photo", t.t("share.aiStyle.photo")), ("anime", t.t("share.aiStyle.anime"))]));
                ui::setting(ui, "Gauge", t.t("share.aiQuality"), "", |ui| list(ui, "share-quality", &mut c.ai_quality, &[("fast", t.t("share.aiQuality.fast")), ("max", t.t("share.aiQuality.max"))]));
            } else if self.screens.is_some() {
                ui::help(ui, t.tx("O aprimorador por IA (Real-ESRGAN) não veio nesta cópia do DarkHub.", "The AI enhancer (Real-ESRGAN) did not come with this copy of DarkHub."));
            }
            ui::setting(ui, "Expand", t.t("share.upscale"), t.tx("Um recorte pequeno fica borrado quando o Discord o estica. Ampliado aqui, não.", "A small cut gets blurry when Discord stretches it. Enlarged here, it does not."), |ui| {
                list(ui, "share-upscale", &mut c.region_upscale, &[("auto", t.t("share.upscale.auto")), ("off", t.t("share.upscale.off")), ("2", "2x"), ("3", "3x"), ("4", "4x")]);
                ui::tip(ui, t.t("share.upscaleHelp"));
            });
            if c.region_upscale != "off" {
                ui::setting(ui, "Image", t.t("share.upscaleMethod"), "", |ui| list(ui, "share-method", &mut c.upscale_method, &[("sharp", t.t("share.upscaleMethod.sharp")), ("smooth", t.t("share.upscaleMethod.smooth"))]));
            }
        });
    }

    fn questions(&mut self, ui: &Ui, t: &I18n, e: &Arc<Share>) {
        if let Some(l) = &self.qr {
            let r = ui::modal(ui.ctx(), egui::Id::unique("share-qr")).show(ui.ctx(), |ui| {
                ui.set_width(300.0);
                ui.vertical_centered(|ui| {
                    ui.add(egui::Label::new(RichText::new(&l.name).font(theme::semibold(15.0)).color(P.strong)).truncate());
                    ui.add_space(8.0);
                    crate::qr(ui, &l.page(), 230.0, t.t("share.qrAlt"));
                    ui.add_space(8.0);
                    ui::help(ui, t.t("share.qrHelp"));
                    ui.add_space(4.0);
                    ui::button(ui, t.tx("Fechar", "Close"), true).clicked()
                }).inner
            });
            if r.inner || r.should_close() {
                self.qr = None;
            }
        }
        let Some(l) = &self.remove else { return };
        let Some(yes) = ui::confirm(ui.ctx(), t, "share-delete", t.tx("Apagar do Susuya?", "Delete from Susuya?"), &format!("{}\n{}", l.name, t.tx("O link para de funcionar agora, para todo mundo. O arquivo no seu PC continua.", "The link stops working now, for everyone. The file on your PC stays.")), t.t("share.delete")) else { return };
        let (e, l) = (e.clone(), l.clone());
        self.remove = None;
        if yes {
            std::thread::spawn(move || {
                let r = reveal(&l.token).ok_or_else(|| say!("A chave para apagar este arquivo não pôde ser aberta.", "The key to delete this file could not be opened.")).and_then(|k| Client::new().delete(&l.id, &k));
                if r.is_ok() {
                    e.change(|d| d.links.retain(|x| x.id != l.id));
                }
                e.tell(r.map(|()| say!("Arquivo apagado do Susuya.", "File deleted from Susuya.")));
            });
        }
    }
}

/// What was clicked on a capture.
enum Do {
    Open,
    Send,
    Enhance,
}

impl dh_core::Page for Page {
    /// The hotkeys work with any page open.
    fn start(&mut self, ctx: &egui::Context) {
        self.bind = true;
        self.open(ctx);
    }
    /// `file:<path>`: another page has something to send. It is only chosen here.
    fn open_tab(&mut self, tab: &str) {
        self.fresh.extend(tab.strip_prefix("file:").map(PathBuf::from));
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
            ui::grid(ui, 380.0, 2, |ui, _| _ = ui::skeleton(ui, vec2(ui.available_width(), 270.0)));
            return;
        };
        if self.screens.is_none() && !self.displays.running() {
            self.displays.start(ui.ctx(), || (shot::displays(), upscaler().is_some()));
        }
        if let Some(Ok(d)) = self.displays.poll() {
            self.screens = Some(d);
        }
        if !std::mem::replace(&mut self.looked, true) {
            let e = e.clone();
            std::thread::spawn(move || e.look());
        }
        let (mut c, links, shots, ai, msg, taking, keys) = {
            let mut s = lock(&e.s);
            // good news goes away by itself; what went wrong stays until the next thing
            if let Some((at, Ok(_))) = &s.msg {
                let age = at.elapsed();
                if age > NEWS { s.msg = None } else { ui.ctx().request_repaint_after(NEWS - age + Duration::from_millis(20)) }
            }
            let now = now();
            (s.d.config.clone(), s.d.links.iter().filter(|l| l.expires_at > now).cloned().collect::<Vec<_>>(), s.shots.clone(), s.ai.clone(), s.msg.clone(), s.taking, s.alive() || e.binding.try_lock().is_err())
        };
        let before = c.clone();

        self.fresh.extend(self.pick.poll().into_iter().flatten());
        self.fresh.extend(ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect::<Vec<_>>()));
        if !self.fresh.is_empty() && !self.stage.running() {
            let new = std::mem::take(&mut self.fresh);
            self.stage.start(ui.ctx(), move || stage(new));
        }
        if let Some(Ok((new, bad))) = self.stage.poll() {
            self.left_out = bad;
            self.left_out.extend(join(&mut self.files, new));
        }

        ui::head(ui, t, |ui| {
            if ui::act(ui, "SlidersHorizontal", t.tx("Ajustes", "Settings"), true).clicked() {
                self.options = !self.options;
            }
            if ui::act(ui, "FolderOpen", t.t("share.openFolder"), true).clicked() {
                sys::open_folder(&c.folder);
            }
        });
        match &msg {
            Some((_, Ok(m))) => ui::notice(ui, P.ok, m.of(t)),
            Some((_, Err(m))) => ui::notice(ui, P.bad, m.of(t)),
            None => {}
        }
        if self.options {
            self.options(ui, t, &mut c);
        }
        let (all, mut tall) = (ui.available_width(), 0.0);
        ui::grid(ui, 380.0, 2, |ui, n| {
            if n == 0 {
                tall = self.capture(ui, t, &e, &mut c, taking, keys);
            } else {
                self.send(ui, t, &e, &mut c, if ui.available_width() < all * 0.6 { tall } else { 0.0 });
            }
        });
        self.sending(ui, t, &e);
        if !links.is_empty() {
            self.links(ui, t, &e, &links);
        }
        self.shots(ui, t, &e, &c, &shots, &ai);
        self.questions(ui, t, &e);
        if c != before {
            e.set(c);
        }
    }
    fn hidden(&mut self, _cx: &mut Cx) {
        (self.looked, self.rec) = (false, Recorder::default());
    }
    fn background(&self, t: &I18n) -> Option<Background> {
        let mut s = lock(&self.e.as_ref()?.s);
        let on = s.d.config.watch && (s.keys.is_some() || s.print.is_some()) && s.alive();
        let c = &s.d.config;
        let keys = [&c.region_hotkey, &c.hotkey].into_iter().map(String::as_str).chain(c.replace.then_some("PrintScreen")).filter(|k| !k.is_empty()).map(dh_core::keyname::shown).collect::<Vec<_>>().join(", ");
        let line = if keys.is_empty() { t.tx("Nenhum atalho escolhido em Susuya.", "No hotkey chosen in Susuya.").into() } else { format!("{}: {keys}", t.tx("Captura a tela por atalho em qualquer programa", "Captures the screen by hotkey in any program")) };
        Some(Background { on, line })
    }
    fn set_background(&mut self, on: bool, _: &egui::Context) {
        let Some(e) = self.e.clone() else { return };
        let c = Config { watch: on, ..lock(&e.s).d.config.clone() };
        e.set(c);
    }
    fn choose(&mut self, on: bool, _: &I18n, _: &egui::Context) -> bool {
        // nobody else polls it while the page was never shown
        if let Some(Ok(e)) = self.load.poll() {
            self.e = Some(e);
        }
        let Some(e) = &self.e else { return false };
        // a file that could not be read is never replaced: the choice waits for a start that reads it
        if e.unread {
            return false;
        }
        let c = Config { watch: on, ..lock(&e.s).d.config.clone() };
        e.set(c); // writes the file also when nothing changed
        true
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        let s = self.e.as_ref()?.s.try_lock().ok()?;
        (!s.sending.is_empty()).then(|| (t.tx("Enviando", "Sending").into(), P.corona))
    }
    /// What was changed a moment ago may still be on its way to the disk.
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        let e = self.e.clone()?;
        Some(Box::new(move || e.write()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkeys_and_plans() {
        for (a, b) in [("ctrl+shift+f12", Some("Ctrl+Shift+F12")), ("shift + CONTROL + x", Some("Ctrl+Shift+X")), ("printscreen", Some("PrintScreen")), ("Num5", Some("Num5")), ("mouse4", Some("Mouse4")), ("Alt+;", Some("Alt+;")), ("ctrl+abnt/", Some("Ctrl+Abnt/")), ("num.", Some("Num.")), ("F25", None), ("Ctrl", None), ("A+B", None), ("Esc", None), ("Ctrl+F1\nSET x", None), ("", None)] {
            assert_eq!(hotkey(a).as_deref(), b, "{a}");
        }
        assert_eq!(plan(2560, 1440, false, false), ("realesr-animevideov3-x2", 2, 2));
        assert_eq!(plan(600, 300, false, true), ("realesr-animevideov3-x4", 4, 4));
        assert_eq!(plan(3000, 300, true, true), ("realesrgan-x4plus-anime", 4, 2));
        assert_eq!((percent("98,08%"), percent("12.50%"), percent("abc"), percent("%")), (Some(98.08), Some(12.5), None, None));
        assert!(good_id("aB-9_") && !good_id("../x") && !good_id(""));
    }

    /// What the AI made is used whole or not at all: nothing half done stays among the pictures.
    #[test]
    fn a_picture_of_the_ai_that_cannot_be_used_is_not_left() {
        let d = std::env::temp_dir().join(format!("dh-share-ai-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (tmp, end) = (d.join(format!("a{HALF}")), d.join("a_ultra.png"));
        std::fs::write(&tmp, "cut in the middle").unwrap();
        assert!(settle(&tmp, &end, None).is_err() && !tmp.exists() && !end.exists());
        image::RgbaImage::new(8, 4).save(&tmp).unwrap(); // black: the card refused the work
        assert!(settle(&tmp, &end, None).is_err() && !tmp.exists() && !end.exists());
        image::RgbaImage::from_pixel(8, 4, image::Rgba([9, 9, 9, 255])).save(&tmp).unwrap();
        assert_eq!(settle(&tmp, &end, Some((4, 2))).unwrap().dimensions(), (4, 2));
        assert!(!tmp.exists() && image::image_dimensions(&end).unwrap() == (4, 2));
        std::fs::remove_dir_all(d).unwrap();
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
        let (ok, bad) = stage(vec![me.clone(), std::env::temp_dir(), me.with_extension("none")]);
        assert_eq!((ok.len(), bad.len()), (1, 2));
        let mut l = ok.clone();
        assert!(ok[0].size > 0 && join(&mut l, stage(vec![me]).0).is_none() && l == ok, "the same file twice is one");
        let mut l: Vec<_> = (0..19).map(|n| Chosen { file: format!("{n}").into(), size: 1 }).collect();
        let bad = join(&mut l, stage(vec![std::env::current_exe().unwrap(), std::env::var_os("ComSpec").unwrap().into()]).0);
        let bad: Vec<Say> = bad.into_iter().collect();
        assert!(l.len() == MANY && bad[0].en.contains("1 were left out"));
        assert!(stopped(1) == cancelled() && stopped(3).en.contains("3 files"));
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
        assert!(matches!(&lock(&e.s).msg, Some((_, Err(m))) if m.pt.contains("damaged.json")));
        assert_eq!(std::fs::read(&kept).unwrap(), b"{broken");
        std::fs::remove_file(kept).unwrap();
        // no hotkey is asked for, so nothing is taken from the user of this PC
        (lock(&e.s).d.config.hotkey, lock(&e.s).d.config.region_hotkey) = Default::default();
        e.bind();
        assert!(lock(&e.s).keys.is_none(), "nothing to watch, no watcher");
    }

    /// The links have what deletes them: a file that another program holds is never replaced by an empty one.
    #[test]
    fn a_file_that_cannot_be_read_is_not_replaced() {
        use std::os::windows::fs::OpenOptionsExt;
        let f = std::env::temp_dir().join(format!("dh-share-held-{}.json", std::process::id()));
        std::fs::write(&f, r#"{"config":{"ttl":21600},"links":[],"imported":true}"#).unwrap();
        let was = std::fs::read(&f).unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&f).unwrap();
        let e = Share::open(f.clone(), Path::new("none"), true, || {});
        drop(held);
        assert!(matches!(&lock(&e.s).msg, Some((_, Err(_)))));
        lock(&e.s).msg = None;
        lock(&e.s).d.config.ttl = 3600;
        e.write();
        assert!(matches!(&lock(&e.s).msg, Some((_, Err(_)))) && std::fs::read(&f).unwrap() == was);
        std::fs::remove_file(f).unwrap();
    }

    #[test]
    fn it_is_drawn_again_only_while_something_is_sent() {
        let f = std::env::temp_dir().join(format!("dh-share-pace-{}.json", std::process::id()));
        let e = Share::open(f, Path::new("none"), true, || {});
        (lock(&e.s).d.config.folder, lock(&e.s).d.config.watch) = ("none".into(), false);
        let mut p = Page { e: Some(e.clone()), ..Default::default() };
        assert!(crate::pace(&mut p) > Duration::from_secs(5), "nothing moves");
        lock(&e.s).sending.push(Sending { n: 1, name: "a.zip".into(), sent: Default::default(), total: 9, cancel: Default::default() });
        let d = crate::pace(&mut p);
        assert!((Duration::from_millis(100)..Duration::from_secs(1)).contains(&d), "{d:?}");
    }

    #[test]
    fn what_changes_is_written_and_how_long_a_link_lasts() {
        let f = std::env::temp_dir().join(format!("dh-share-set-{}.json", std::process::id()));
        let e = Share::open(f.clone(), Path::new("none"), true, || {});
        let c = Config { ttl: 86400, watch: false, folder: std::env::temp_dir().join("none"), ..Default::default() };
        e.set(c.clone());
        assert_eq!(lock(&e.s).d.config, c, "it counts at once");
        e.write();
        let read: Saved = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        assert_eq!(read.config, c);
        assert!(serde_json::from_str::<Saved>(r#"{"config":{"ttl":3600}}"#).unwrap().config.watch, "who had the hotkeys before the switch keeps them");
        std::thread::sleep(Duration::from_millis(100)); // the writer of `set`
        std::fs::remove_file(f).unwrap();

        let t = I18n::new(dh_core::i18n::Lang::Pt);
        let l = |min: i64| left(&t, &Link { expires_at: min * 60_000, ..Default::default() }, 0);
        assert_eq!((l(1439).0.as_str(), l(60).1, l(59).0.as_str(), l(5).1, l(0).0.as_str()), ("expira em 23 h", P.soft, "expira em 59 min", P.warn, "expira em 1 min"));
        assert_eq!((look_of("a.ZIP").0, look_of("b.mp4").0, look_of("c").0, look_of("d.pdf").0), ("FileArchive", "Film", "File", "FileText"));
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
        // what 1.2.2 wrote by itself is not a choice; the switch of now is
        let keys = |s: &str| serde_json::from_str::<Config>(s).unwrap().replace;
        assert!(keys(r#"{"replace":false}"#) && !keys(r#"{"printKeys":false}"#));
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

    #[test]
    fn a_choice_made_before_the_file_was_read_is_kept() {
        use dh_core::Page as _;
        let d = std::env::temp_dir().join(format!("dh-share-choose-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        // no key to watch: no program and no hook starts here
        std::fs::write(d.join("share.json"), r#"{"config":{"watch":true,"printKeys":false,"hotkey":"","regionHotkey":"","folder":"none"},"imported":true}"#).unwrap();
        let (ctx, t) = (egui::Context::default(), I18n::new(dh_core::i18n::Lang::En));
        let mut p = Page::default();
        assert!(!dh_core::Page::choose(&mut p, false, &t, &ctx) && p.background(&t).is_none());
        let (file, none) = (d.join("share.json"), d.clone());
        p.load.start(&ctx, move || Share::open(file, &none, false, || {}));
        assert!((0..2000).any(|_| dh_core::Page::choose(&mut p, false, &t, &ctx) || { std::thread::sleep(Duration::from_millis(5)); false }));
        assert!(!p.background(&t).unwrap().on);
        p.close().unwrap()();
        assert!(std::fs::read_to_string(d.join("share.json")).unwrap().contains(r#""watch": false"#));
        std::fs::remove_dir_all(d).unwrap();
    }
}
