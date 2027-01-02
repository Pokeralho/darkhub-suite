//! Video downloads through yt-dlp: engine kept current with its published SHA-256, command lines, progress and errors.
use crate::ytlogin;
use serde_json::Value;
use dh_core::{proc::{self, Ran}, sys::{self, on_path}, web};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, SystemTime};

const RELEASE: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
/// QuickJS-ng, which runs the scripts of YouTube for yt-dlp on a PC without Node. Looked for by yt-dlp in its own folder.
const JS: (&str, &str) = ("https://github.com/quickjs-ng/quickjs/releases/download/v0.19.0/qjs-windows-x86_64.exe", "b1315b129faab4fd7fa466946289f33446917476e86cbb5ad523124318e6628c");
const CHECK_EVERY: Duration = Duration::from_secs(12 * 3600);
pub const BROWSERS: [&str; 6] = ["firefox", "chrome", "edge", "brave", "opera", "vivaldi"];

pub const CONTAINERS: [&str; 3] = ["mp4", "mkv", "webm"];
pub const AUDIO: [&str; 5] = ["mp3", "m4a", "opus", "flac", "wav"];

pub const CLIENTS: [&str; 5] = ["", "tv", "mweb", "web_safari", "web_embedded"];
pub const SPONSOR: [&str; 8] = ["sponsor", "selfpromo", "interaction", "intro", "outro", "preview", "music_offtopic", "filler"];

/// What the user chose, remembered between downloads. Text from the settings file is checked again in `download_args`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Options {
    pub dir: PathBuf,
    pub audio: bool,
    /// One of `AUDIO`.
    pub sound: String,
    /// Best quality up to this height; 0 = no limit.
    pub height: u32,
    pub container: String,
    /// "best", "h264" or "av1".
    pub codec: String,
    pub cover: bool,
    pub tags: bool,
    pub subtitles: bool,
    pub auto_subtitles: bool,
    pub languages: String,
    /// "", "embed" or "split".
    pub chapters: String,
    pub sponsor: Vec<String>,
    pub sponsor_mark: bool,
    pub rate: String,
    pub skip_done: bool,
    pub cover_file: bool,
    pub description: bool,
    pub client: String,
    pub interval: u32,
    pub cookies_browser: Option<String>,
    pub cookies_file: Option<PathBuf>,
    // of this video only: `lasting` leaves it out
    pub playlist: bool,
    pub format: String,
    pub from: String,
    pub to: String,
    /// Length of the whole video; 0 = unknown.
    pub seconds: f64,
    pub items: String,
    /// What the search already read of this video: YouTube blocks who asks too much, and the download asks for nothing again.
    /// Its addresses last for hours and may be of the account: never on the disk.
    #[serde(skip)]
    pub known: String,
}
impl Options {
    /// What counts for the next videos too.
    pub fn lasting(&self) -> Self {
        let s = String::new;
        Self { playlist: false, format: s(), from: s(), to: s(), seconds: 0.0, items: s(), known: s(), ..self.clone() }
    }
}
impl Default for Options {
    fn default() -> Self {
        let s = String::new;
        Self {
            dir: downloads(),
            audio: false, sound: "mp3".into(), height: 1080, container: "mp4".into(), codec: "best".into(), cover: true, tags: true, subtitles: false, auto_subtitles: false, languages: "pt.*,en.*".into(), chapters: "embed".into(),
            sponsor: vec![], sponsor_mark: false, rate: s(), skip_done: false, cover_file: false, description: false, client: s(), interval: 0, cookies_browser: None, cookies_file: None,
            playlist: false, format: s(), from: s(), to: s(), seconds: 0.0, items: s(), known: s(),
        }
    }
}

/// The folder of downloads as Windows has it: many people move it to another disk.
fn downloads() -> PathBuf {
    use windows::Win32::UI::Shell::{FOLDERID_Downloads, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    let known = unsafe {
        SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None).ok().and_then(|p| {
            let s = p.to_string().ok();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.as_ptr().cast()));
            s
        })
    };
    known.map_or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default().join("Downloads"), Into::into)
}

/// A failure: `code` has a text in the catalogue (`youtube.err.*`), `detail` is the original message.
#[derive(Clone, Debug, PartialEq)]
pub struct Fail {
    pub code: &'static str,
    pub detail: String,
}
type R<T> = Result<T, Fail>;
fn fail<T>(code: &'static str, detail: impl ToString) -> R<T> {
    Err(Fail { code, detail: detail.to_string() })
}

pub fn clean_url(raw: &str) -> Option<String> {
    let s = raw.trim();
    let s = if regex::Regex::new(r"(?i)^[a-z][a-z0-9+.-]*:").unwrap().is_match(s) { s.to_string() } else { format!("https://{s}") };
    let rest = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next()?;
    (host.contains('.') && !s.chars().any(|c| c.is_whitespace() || c.is_control())).then_some(s)
}

/// The link of a video that also says the playlist where it was open: the video is what was copied.
pub fn one_video(url: &str) -> bool {
    let (base, query) = url.split('#').next().unwrap_or("").split_once('?').unwrap_or((url, ""));
    let has = |k: &str| query.split('&').any(|p| p.strip_prefix(k).is_some_and(|v| !v.is_empty()));
    has("list=") && (has("v=") || base.split_once("://").and_then(|(_, r)| r.strip_prefix("youtu.be/")).is_some_and(|id| !id.is_empty()))
}

pub fn youtube(url: &str) -> bool {
    let h = url.split_once("://").map_or("", |(_, r)| r).split(['/', '?', '#', ':']).next().unwrap_or("").to_ascii_lowercase();
    ["youtube.com", "youtu.be"].iter().any(|d| h == *d || h.strip_suffix(d).is_some_and(|x| x.ends_with('.')))
}

/// The page of one video of YouTube, from any of its links.
pub fn watch_page(url: &str) -> Option<String> {
    let id = regex::Regex::new(r"(?:[?&]v=|youtu\.be/|/(?:shorts|live|embed)/)([\w-]{11})(?:[?&#/]|$)").unwrap().captures(url).filter(|_| youtube(url))?;
    Some(format!("https://www.youtube.com/watch?v={}", &id[1]))
}

/// "1:30", "01:02:03" or "90" in seconds.
pub fn parse_time(s: &str) -> Option<f64> {
    regex::Regex::new(r"^((\d{1,2}:)?\d{1,2}:\d{2}(\.\d+)?|\d+(\.\d+)?)$").unwrap().is_match(s.trim()).then(|| s.trim().split(':').fold(0.0, |a, p| a * 60.0 + p.parse::<f64>().unwrap_or(0.0)))
}

/// Why the part that was typed cannot be downloaded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trim {
    Text,
    Order,
    /// It begins after the video ends.
    Past,
}
/// The part of the video that was asked for: from where, and to where when it is not the end. `None`: all of it.
pub fn piece(o: &Options) -> Result<Option<(f64, Option<f64>)>, Trim> {
    let read = |s: &str| if s.trim().is_empty() { Ok(None) } else { parse_time(s).map(Some).ok_or(Trim::Text) };
    let (from, to) = (read(&o.from)?, read(&o.to)?);
    if from.is_none() && to.is_none() {
        return Ok(None);
    }
    let from = from.unwrap_or(0.0);
    if to.is_some_and(|t| t <= from) {
        return Err(Trim::Order);
    }
    if o.seconds > 0.0 && from >= o.seconds {
        return Err(Trim::Past);
    }
    Ok(Some((from, to)))
}
/// How long that part is, when it is known.
pub fn piece_length(o: &Options) -> Option<f64> {
    let (from, to) = piece(o).ok()??;
    let end = if o.seconds > 0.0 { o.seconds } else { f64::INFINITY };
    Some(to.unwrap_or(f64::INFINITY).min(end) - from).filter(|l| l.is_finite())
}

fn connection(o: &Options) -> Vec<String> {
    let mut a: Vec<String> = ["--ignore-config", "--encoding", "utf-8"].map(Into::into).into();
    a.extend(["--js-runtimes".into(), node().map_or("quickjs".into(), |n| format!("node:{}", n.display()))]);
    if let Some(d) = ffmpeg().and_then(|f| f.parent().map(Path::to_path_buf)) {
        a.extend(["--ffmpeg-location".into(), d.display().to_string()]);
    }
    if let Some(f) = &o.cookies_file {
        a.extend(["--cookies".into(), f.display().to_string()]);
    } else if let Some(b) = o.cookies_browser.as_ref().filter(|b| BROWSERS.contains(&b.as_str())) {
        a.extend(["--cookies-from-browser".into(), b.clone()]);
    }
    if CLIENTS[1..].contains(&o.client.as_str()) {
        a.extend(["--extractor-args".into(), format!("youtube:player_client={}", o.client)]);
    }
    a
}

const PROGRESS: &str = "download:DHP|%(progress.status)s|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.eta)s|%(info.vcodec)s|%(info.acodec)s|%(info.playlist_autonumber)s|%(info.n_entries)s|%(progress.fragment_index)s|%(progress.fragment_count)s";

/// `archive`: the list of what was already downloaded.
pub fn download_args(url: &str, o: &Options, archive: &Path) -> R<Vec<String>> {
    let matches = |r: &str, s: &str| regex::Regex::new(r).unwrap().is_match(s);
    let one_of = |list: &[&'static str], s: &str| list.iter().find(|x| **x == s).copied().unwrap_or(list[0]);
    let (sound, container) = (one_of(&AUDIO, &o.sound), one_of(&CONTAINERS, &o.container));
    let mut a = connection(o);
    let mut add = |x: &[&str]| a.extend(x.iter().map(|s| s.to_string()));
    // a typo must not download the whole video
    let Ok(trim) = piece(o) else { return fail("bad-trim", "") };
    let clock = |s: f64| format!("{}m{:02}s", s as u64 / 60, s % 60.0);
    let cut = trim.map_or(String::new(), |(from, to)| format!(" ({}-{})", clock(from), to.map_or(String::new(), clock)));
    // what differs is part of the name, or yt-dlp takes one for the other and downloads nothing: 720p and 1080p, two parts
    // of a video, two videos with the same title (in a playlist the number does it)
    let res = if o.audio { "" } else { "%(height& [{}p]| [video])s" };
    let id = if o.playlist { "" } else { " [%(id).40B]" };
    let name = format!("%(title).180B{cut}{res}{id}.%(ext)s");
    let template = if o.playlist { format!("%(playlist_title,playlist)s/%(playlist_index)02d - {name}") } else { name };
    add(&["--newline", "--progress", "--no-quiet", "--no-simulate", "--progress-template", PROGRESS, "--print", "after_move:DHF|%(filepath)s"]);
    add(&["-P", &o.dir.display().to_string(), "-o", &template, "--windows-filenames", "--no-mtime", "--retries", "10", "--fragment-retries", "10", "--concurrent-fragments", "4"]);
    add(&[if o.playlist { "--yes-playlist" } else { "--no-playlist" }]);
    let items: String = o.items.split_whitespace().collect();
    if !o.playlist {
        add(&["--playlist-items", "1"]);
    } else if !items.is_empty() {
        if !matches(r"^(\d+(-\d*)?|-\d+)(,(\d+(-\d*)?|-\d+))*$", &items) {
            return fail("bad-items", items);
        }
        add(&["--playlist-items", &items]);
    }
    if o.tags {
        add(&["--embed-metadata"]);
    }
    if o.cover && ["mp3", "flac", "opus", "m4a", "mp4", "mkv"].contains(if o.audio { &sound } else { &container }) {
        add(&["--embed-thumbnail"]);
    }
    if o.audio {
        add(&["-f", "ba/b", "-x", "--audio-format", sound]);
        if sound == "mp3" {
            add(&["--audio-quality", "320K"]);
        }
    } else {
        // `res` is the shorter side, so 1080p means the same for a vertical Short
        let res = if o.height > 0 { format!("res:{}", o.height) } else { "res".into() };
        let best = match (o.codec.as_str(), o.height) {
            ("av1", 0) => "vcodec:av01,res".into(),
            // AV1 may exist only above the limit: the resolution decides first
            ("av1", _) => format!("{res},vcodec:av01"),
            _ => res.clone(),
        };
        let sort = match container {
            "webm" => format!("ext:webm:webm,{best}"), // WebM holds neither H.264 nor AAC
            _ if o.codec == "h264" => format!("vcodec:h264,{res},acodec:m4a"),
            "mp4" => format!("{best},acodec:m4a"), // many players are mute with Opus in MP4
            _ => best,
        };
        let which = match o.format.trim() {
            "" => "bv*+ba/b".into(),
            f if matches(r"^[\w.+-]{1,60}$", f) => format!("{f}+ba/{f}"),
            f => return fail("format", f),
        };
        add(&["-f", &which, "--merge-output-format", container, "-S", &sort]);
        if o.subtitles {
            let mut l: Vec<&str> = o.languages.split(',').map(str::trim).filter(|x| matches(r"^[a-zA-Z.*-]{1,12}$", x)).take(8).collect();
            if l.is_empty() {
                l = vec!["pt.*", "en.*"];
            }
            add(&["--write-subs", "--sub-langs", &l.join(","), "--embed-subs"]);
            if o.auto_subtitles {
                add(&["--write-auto-subs"]);
            }
            if container != "webm" {
                add(&["--convert-subs", "srt"]);
            }
        }
    }
    match o.chapters.as_str() {
        "embed" => add(&["--embed-chapters"]),
        "split" => add(&["--split-chapters", "-o", "chapter:%(title).120B/%(section_number)02d - %(section_title).120B.%(ext)s"]),
        _ => {}
    }
    let cut: Vec<&str> = SPONSOR.into_iter().filter(|c| o.sponsor.iter().any(|x| x == c)).collect();
    if !cut.is_empty() {
        add(&[if o.sponsor_mark { "--sponsorblock-mark" } else { "--sponsorblock-remove" }, &cut.join(",")]);
    }
    let rate = o.rate.trim().to_uppercase();
    if !rate.is_empty() {
        if !matches(r"^\d+(\.\d+)?[KMG]?$", &rate) {
            return fail("bad-rate", rate);
        }
        add(&["-r", &rate]);
    }
    if o.interval > 0 {
        let n = o.interval.min(60).to_string();
        add(&["--sleep-interval", &n, "--max-sleep-interval", &n]);
    } else if o.playlist && youtube(url) {
        // a whole list at full speed is what makes YouTube block the connection
        add(&["--sleep-interval", "5", "--max-sleep-interval", "10"]);
    }
    // a part is not the whole: it neither counts as downloaded nor is skipped for it
    if o.skip_done && trim.is_none() {
        add(&["--download-archive", &archive.display().to_string()]);
    }
    if o.description {
        add(&["--write-description"]);
    }
    if o.cover_file {
        add(&["--write-thumbnail", "--convert-thumbnails", "jpg"]);
    }
    if let Some((from, to)) = trim {
        // ffmpeg downloads a part, and only says how far it is when asked to
        add(&["--download-sections", &format!("*{from}-{}", to.map_or("inf".into(), |t| t.to_string())), "--force-keyframes-at-cuts", "--downloader-args", "ffmpeg:-progress pipe:1"]);
    }
    add(&["--", url]);
    Ok(a)
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Progress {
    /// Suffix of `youtube.stage.*`.
    pub stage: &'static str,
    pub percent: f64,
    pub item: u32,
    pub items: u32,
    pub speed: Option<f64>,
    pub eta: Option<f64>,
}

/// Video and audio are separate downloads: video fills 0-88, audio 88-96, conversion the rest, spread over the playlist.
pub struct Parser {
    pub files: Vec<PathBuf>,
    /// Items skipped because the file or the list of downloads already had them.
    pub there: usize,
    pub now: Progress,
    saw_video: bool,
    /// Seconds of the part that was asked for, and how many of them are done.
    cut: Option<f64>,
    cut_done: f64,
}

impl Default for Parser {
    fn default() -> Self {
        Self { files: vec![], there: 0, now: Progress { stage: "preparing", item: 1, items: 1, ..Default::default() }, saw_video: false, cut: None, cut_done: 0.0 }
    }
}

impl Parser {
    fn at(&mut self, stage: &'static str, p: f64) {
        self.now.stage = stage;
        self.now.percent = self.now.percent.max(((f64::from(self.now.item) - 1.0 + p / 100.0) / f64::from(self.now.items) * 100.0).min(100.0));
    }
    pub fn push(&mut self, line: &str) {
        let line = line.trim();
        if let Some(f) = line.strip_prefix("DHF|") {
            self.files.push(f.into());
        } else if let (Some(all), Some(v)) = (self.cut, line.strip_prefix("out_time_us=")) {
            let Ok(us) = v.trim().parse::<f64>() else { return };
            self.cut_done = (us / 1e6).clamp(0.0, all);
            self.at("file", self.cut_done / all * 96.0);
        } else if let (Some(all), Some(v)) = (self.cut, line.strip_prefix("speed=")) {
            // how many seconds of video come in one second
            let rate = v.trim().trim_end_matches('x').parse::<f64>().ok().filter(|r| *r > 0.0);
            (self.now.speed, self.now.eta) = (None, rate.map(|r| (all - self.cut_done) / r));
        } else if let Some(r) = line.strip_prefix("[download] Downloading item ") {
            let mut n = r.split(" of ").filter_map(|x| x.trim().parse().ok());
            if let (Some(i), Some(of)) = (n.next(), n.next()) {
                (self.now.item, self.now.items, self.saw_video) = (i, u32::max(of, 1), false);
                self.at("item", 0.0);
            }
        } else if line.ends_with("has already been downloaded") || line.contains("has already been recorded in the archive") {
            self.there += 1;
        } else if line.starts_with("DHP|") {
            let f: Vec<&str> = line.split('|').collect();
            if f.len() < 13 {
                return;
            }
            let num = |i: usize| f[i].parse::<f64>().ok().filter(|v| v.is_finite());
            let part = match (num(2), num(3).or(num(4)).filter(|t| *t > 0.0), num(11), num(12).filter(|t| *t > 0.0)) {
                (Some(d), Some(t), ..) => d / t,
                (_, None, Some(i), Some(n)) => i / n,
                _ => 0.0,
            }.clamp(0.0, 1.0);
            (self.now.speed, self.now.eta) = (num(5), num(6));
            let video_only = f[7] != "none" && f[7] != "NA" && f[8] == "none";
            self.saw_video |= video_only;
            let p = if video_only { part * 88.0 } else if self.saw_video { 88.0 + part * 8.0 } else { part * 96.0 };
            self.at(if video_only { "video" } else if f[7] == "none" { "audio" } else { "file" }, p);
        } else if ["[ExtractAudio]", "[Merger]", "[SplitChapters]", "[VideoConvertor]", "[VideoRemuxer]", "[EmbedThumbnail]", "[ThumbnailsConvertor]", "[Metadata]", "[ModifyChapters]", "[EmbedSubtitle]", "[SubtitlesConvertor]"].iter().any(|t| line.starts_with(t)) {
            (self.now.speed, self.now.eta) = (None, None);
            self.at("processing", 97.0);
        }
    }
}

pub fn classify(stderr: &str) -> Fail {
    let errors: Vec<&str> = stderr.lines().filter(|l| l.starts_with("ERROR:")).collect();
    let last = errors.last().copied().or_else(|| stderr.trim().lines().last()).unwrap_or("");
    let detail: String = last.trim_start_matches("ERROR:").trim().chars().take(400).collect();
    let text = if errors.is_empty() { stderr.to_string() } else { errors.join("\n") };
    let rules = [
        ("cookies-browser", r"(?i)could not (find|copy).*cookies?|failed to decrypt|DPAPI|app.?bound|cookies? database|unsupported keyring"),
        ("age", r"(?i)confirm your age|age.restricted|inappropriate for some users"),
        ("bot", r"(?i)not a bot|sign in to confirm"),
        ("rate-limit", r"(?i)HTTP Error 429|too many requests|rate.?limit"),
        ("private", r"(?i)private video|video is private|members.only|join this channel|login required|requires? (purchase|payment)|premium|HTTP Error 401"),
        ("geo", r"(?i)not (made this video )?available in your (country|location)|geo.?restrict"),
        ("live", r"(?i)live event will begin|premieres in|is not currently live"),
        ("unavailable", r"(?i)video (is )?(unavailable|not available)|has been removed|no longer available|does not exist|HTTP Error 404|HTTP Error 410|account .* terminated"),
        ("drm", r"DRM"),
        ("unsupported", r"(?i)unsupported url|no video formats found|no suitable extractor"),
        ("format", r"(?i)requested format is not available"),
        ("folder", r"(?i)unable to (create directory|open for writing)|WinError (3|5|21)\b"),
        ("disk", r"(?i)no space left|errno 28"),
        ("refused", r"(?i)HTTP Error 403"),
        // the network asks for a sign-in: the proxy of a company, or the Wi-Fi of a hotel
        ("gate", r"HTTP Error (407|511)"),
        ("certificate", r"CERTIFICATE_VERIFY_FAILED"),
        ("server", r"HTTP Error 5\d\d"),
        // the text of Windows after the number comes in its own language
        ("network", r"(?i)getaddrinfo|timed out|connection (reset|refused|aborted)|unable to connect|network is unreachable|failed to resolve|WinError 100\d\d\b|bytes read, \d+ more expected"),
    ];
    let code = rules.iter().find(|(_, r)| regex::Regex::new(r).unwrap().is_match(&text)).map_or("unknown", |r| r.0);
    Fail { code, detail }
}

#[derive(Clone, Debug, Default)]
pub struct Info {
    pub playlist: bool,
    pub title: String,
    pub author: String,
    pub seconds: f64,
    pub views: f64,
    pub max_height: u32,
    pub count: usize,
    /// Title and seconds.
    pub entries: Vec<(String, f64)>,
    pub formats: Vec<Format>,
    pub picture: Option<Vec<u8>>,
    picture_url: String,
    /// As yt-dlp wrote it, of one video of YouTube.
    pub raw: String,
    /// YouTube refuses this connection: only what it tells everybody is known.
    pub blocked: bool,
}
/// One exact stream, for who wants to choose it.
#[derive(Clone, Debug, Default)]
pub struct Format {
    pub id: String,
    /// Extension, codec, size of the picture and frames.
    pub text: String,
    pub bytes: f64,
}

pub fn summarize(d: &Value) -> Info {
    let s = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_string();
    let author = Some(s(d, "uploader")).filter(|x| !x.is_empty()).unwrap_or_else(|| s(d, "channel"));
    if d["_type"] == "playlist" || d["entries"].is_array() {
        let e: Vec<&Value> = d["entries"].as_array().into_iter().flatten().filter(|e| !e.is_null()).collect();
        return Info { playlist: true, title: s(d, "title"), author, count: e.len(), entries: e.iter().take(200).map(|e| (Some(s(e, "title")).filter(|t| !t.is_empty()).unwrap_or_else(|| s(e, "id")), e["duration"].as_f64().unwrap_or(0.0))).collect(), picture_url: picture(d), ..Default::default() };
    }
    let video: Vec<&Value> = d["formats"].as_array().into_iter().flatten().filter(|f| f["vcodec"].as_str().is_some_and(|v| v != "none")).collect();
    let max_height = video.iter().map(|f| f["height"].as_f64().unwrap_or(0.0).min(f["width"].as_f64().unwrap_or(f64::MAX)) as u32).max().unwrap_or(0);
    let formats = video.iter().rev().filter(|f| f["format_id"].is_string()).map(|f| {
        let codec = s(f, "vcodec");
        let mut t = vec![s(f, "ext"), codec.split('.').next().unwrap_or("").into(), s(f, "resolution")];
        t.extend(f["fps"].as_f64().map(|v| format!("{v:.0} fps")));
        t.retain(|x| !x.is_empty());
        Format { id: s(f, "format_id"), text: t.join(" · "), bytes: f["filesize"].as_f64().or(f["filesize_approx"].as_f64()).unwrap_or(0.0) }
    }).collect();
    Info { title: s(d, "title"), author, seconds: d["duration"].as_f64().unwrap_or(0.0), views: d["view_count"].as_f64().unwrap_or(0.0), max_height, count: 1, formats, picture_url: picture(d), ..Default::default() }
}
/// The smallest cover that is wide enough to show.
fn picture(d: &Value) -> String {
    let all = || d["thumbnails"].as_array().into_iter().flatten().filter(|t| t["url"].as_str().is_some_and(|u| u.starts_with("https://")));
    let w = |t: &&Value| t["width"].as_u64().unwrap_or(0);
    all().filter(|t| w(t) >= 300).min_by_key(w).and_then(|t| t["url"].as_str()).or(d["thumbnail"].as_str().filter(|u| u.starts_with("https://"))).unwrap_or("").to_string()
}

// ---- programs ----

/// Node, when it is one that yt-dlp takes (22 or later).
fn node() -> Option<&'static PathBuf> {
    static IT: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    IT.get_or_init(|| on_path("node.exe").filter(|n| {
        let mut c = proc::for_user(n);
        c.arg("--version");
        proc::output(c, Duration::from_secs(20)).is_ok_and(|v| new_enough(&v))
    })).as_ref()
}
fn new_enough(v: &str) -> bool {
    v.trim().trim_start_matches('v').split('.').next().and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| n >= 22)
}

pub fn ffmpeg() -> Option<PathBuf> {
    sys::bundled("node_modules/ffmpeg-static/ffmpeg.exe").or_else(|| on_path("ffmpeg.exe"))
}

pub fn parse_sums(text: &str, asset: &str) -> Option<String> {
    text.lines().filter_map(|l| l.trim().split_once(char::is_whitespace)).find(|(h, n)| n.trim_start().trim_start_matches('*') == asset && h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())).map(|x| x.0.to_lowercase())
}

pub fn installed(tools: &Path) -> bool {
    std::fs::metadata(tools.join("yt-dlp.exe")).is_ok_and(|m| m.len() > 1 << 20)
}
/// Path of a current yt-dlp. Installed only after its SHA-256 matches the published one. Offline, the installed copy is used.
pub fn engine(tools: &Path, force: bool, cancel: &AtomicBool) -> R<PathBuf> {
    static ONE: Mutex<()> = Mutex::new(());
    let _only_one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let exe = tools.join("yt-dlp.exe");
    let stamp = tools.join("yt-dlp.checked");
    let have = installed(tools);
    let fresh = std::fs::metadata(&stamp).and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|d| d < CHECK_EVERY);
    let js = tools.join("qjs.exe");
    if node().is_none() && !js.is_file() {
        // without it yt-dlp still has what needs no script
        _ = web::download(JS.0, &js, Some(JS.1), 20 << 20, cancel, |_, _| {});
    }
    if have && fresh && !force {
        return Ok(exe);
    }
    let update = || -> Result<(), String> {
        let want = parse_sums(&web::get_text(&format!("{RELEASE}/SHA2-256SUMS"))?, "yt-dlp.exe").ok_or("SHA2-256SUMS")?;
        if !have || web::sha256_file(&exe).map_err(|e| e.to_string())? != want {
            web::download(&format!("{RELEASE}/yt-dlp.exe"), &exe, Some(&want), 200 << 20, cancel, |_, _| {})?;
        }
        std::fs::write(&stamp, b"").map_err(|e| e.to_string())
    };
    match update() {
        _ if cancel.load(Relaxed) => fail("cancelled", ""),
        Err(e) if !have || force => fail("network", format!("yt-dlp: {e}")),
        _ => Ok(exe),
    }
}

pub fn version(exe: &Path) -> Option<String> {
    let mut c = proc::for_user(exe);
    c.args(["--ignore-config", "--version"]);
    proc::output(c, Duration::from_secs(60)).ok().map(|s| s.trim().to_string())
}

fn run(exe: &Path, args: &[String], silence: Duration, cancel: &AtomicBool, line: impl FnMut(String)) -> R<Ran> {
    let mut c = proc::for_user(exe); // it sits in the folder of the person, and starts Node from PATH
    c.args(args);
    proc::run(c, None, silence, cancel, line).map_err(|e| match e {
        proc::Stop::Cancelled => Fail { code: "cancelled", detail: String::new() },
        proc::Stop::Silent(d) => Fail { code: "timeout", detail: d },
        proc::Stop::NotStarted(d) => Fail { code: "unknown", detail: d },
    })
}

/// YouTube refuses who is not signed in, or who asked too much: it passes by itself after some time.
pub fn passes(tools: &Path, url: &str, o: &Options, f: &Fail) -> bool {
    let account = || o.cookies_browser.is_some() || o.cookies_file.is_some() || ytlogin::signed(tools);
    youtube(url) && (f.code == "rate-limit" || f.code == "bot" && !account())
}
/// Name, author and cover of a video as YouTube gives them to any page that shows it (oEmbed).
fn glimpse(url: &str) -> Option<Info> {
    let r = web::agent(Duration::from_secs(15)).get("https://www.youtube.com/oembed").query("format", "json").query("url", watch_page(url)?).call();
    let d: Value = serde_json::from_str(&r.ok()?.body_mut().with_config().limit(1 << 20).read_to_string().ok()?).ok()?;
    let s = |k: &str| d[k].as_str().unwrap_or("").to_string();
    let i = Info { title: s("title"), author: s("author_name"), count: 1, picture_url: s("thumbnail_url"), blocked: true, ..Default::default() };
    Some(i).filter(|i| !i.title.is_empty())
}
fn cover(i: &mut Info) {
    if i.picture_url.starts_with("https://") {
        // a cover that does not come is not a failure of the search
        i.picture = web::agent(Duration::from_secs(15)).get(&i.picture_url).call().ok().and_then(|mut r| r.body_mut().with_config().limit(4 << 20).read_to_vec().ok()).filter(|b| image::guess_format(b).is_ok());
    }
}

pub fn lookup(tools: &Path, url: &str, o: &Options, cancel: &AtomicBool) -> R<Info> {
    connected(o)?;
    let asked = o;
    let (o, lent) = &session(tools, o)?;
    let exe = engine(tools, false, cancel)?;
    let mut a = connection(o);
    a.extend(["-J", "--flat-playlist", "--", url].map(String::from));
    let mut out = String::new();
    let r = run(&exe, &a, Duration::from_secs(90), cancel, |l| out += &l)?;
    let over = note(lent, &r.stderr);
    if r.code != Some(0) {
        let f = if over { ENDED } else { classify(&r.stderr) };
        let mut i = Some(()).filter(|()| passes(tools, url, asked, &f)).and_then(|()| glimpse(url)).ok_or(f)?;
        cover(&mut i);
        return Ok(i);
    }
    let mut i = summarize(&serde_json::from_str(&out).or_else(|e| fail("unknown", e))?);
    if !i.playlist && youtube(url) {
        i.raw = out;
    }
    cover(&mut i);
    Ok(i)
}

pub struct Done {
    pub files: Vec<PathBuf>,
    /// Some items failed though others were saved.
    pub failed: usize,
    /// What yt-dlp said of each one.
    pub why: Vec<String>,
    pub there: usize,
}

fn connected(o: &Options) -> R<()> {
    match &o.cookies_file {
        Some(f) if !f.is_file() => fail("cookies-missing", f.display()),
        _ => Ok(()),
    }
}

/// The Google sign-in is used unless the user chose a browser or a file.
fn session(tools: &Path, o: &Options) -> R<(Options, Option<ytlogin::Lent>)> {
    let lent = if o.cookies_browser.is_none() && o.cookies_file.is_none() { ytlogin::lend(tools)? } else { None };
    Ok((Options { cookies_file: lent.as_ref().map(|l| l.file()).or(o.cookies_file.clone()), ..o.clone() }, lent))
}

const ENDED: Fail = Fail { code: "ended", detail: String::new() };
/// Writes down that YouTube ended the session, when it says so.
fn note(lent: &Option<ytlogin::Lent>, stderr: &str) -> bool {
    let over = lent.is_some() && ytlogin::says_ended(stderr);
    if let Some(l) = lent.as_ref().filter(|_| over) {
        l.end();
    }
    over
}

pub fn download(tools: &Path, url: &str, o: &Options, cancel: &AtomicBool, progress: &Mutex<Progress>) -> R<Done> {
    connected(o)?;
    let (o, lent) = &session(tools, o)?;
    // the same video as MP3 is another download: one list for each kind
    let mut args = download_args(url, o, &tools.join(if o.audio { "done-audio.txt" } else { "done-video.txt" }))?;
    // the search does not ask for subtitles. When what it read no longer serves, yt-dlp asks again by itself
    let _known = if o.known.is_empty() || o.playlist || o.subtitles { None } else { ytlogin::known(tools, &o.known) }.inspect(|k| {
        args.truncate(args.len() - 2);
        args.extend(["--load-info-json".into(), k.0.display().to_string()]);
    });
    let exe = engine(tools, false, cancel)?;
    let mut p = Parser { cut: piece_length(o).filter(|l| *l > 0.0), ..Default::default() };
    // yt-dlp gives up on a silent site by itself; ffmpeg says nothing while it turns ten hours of music into MP3
    let r = run(&exe, &args, Duration::from_secs(3 * 3600), cancel, |l| {
        p.push(&l);
        *progress.lock().unwrap_or_else(|e| e.into_inner()) = p.now.clone();
    })?;
    let over = note(lent, &r.stderr);
    if r.code != Some(0) && p.files.is_empty() {
        return Err(if over { ENDED } else { classify(&r.stderr) });
    }
    let why: Vec<String> = if r.code == Some(0) { vec![] } else { r.stderr.lines().filter_map(|l| l.strip_prefix("ERROR:")).map(|l| l.trim().chars().take(300).collect()).collect() };
    let failed = if r.code == Some(0) { 0 } else { why.len().max(1) };
    Ok(Done { files: p.files, failed, why, there: p.there })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_page_of_a_video_is_known_from_any_link() {
        for u in ["https://youtu.be/dQw4w9WgXcQ?si=a", "https://www.youtube.com/watch?list=x&v=dQw4w9WgXcQ&t=3", "https://music.youtube.com/watch?v=dQw4w9WgXcQ", "https://m.youtube.com/shorts/dQw4w9WgXcQ"] {
            assert_eq!(watch_page(u).as_deref(), Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ"), "{u}");
        }
        for u in ["https://www.youtube.com/playlist?list=PLx", "https://evil.net/watch?v=dQw4w9WgXcQ", "https://www.youtube.com/@canal"] {
            assert_eq!(watch_page(u), None, "{u}");
        }
        let (f, none) = (|code| Fail { code, detail: String::new() }, Path::new("Q:/nowhere"));
        let (yt, o) = ("https://youtu.be/dQw4w9WgXcQ", Options::default());
        assert!(passes(none, yt, &o, &f("bot")) && passes(none, yt, &o, &f("rate-limit")));
        assert!(!passes(none, yt, &o, &f("age")) && !passes(none, "https://x.com/a", &o, &f("rate-limit")));
        assert!(!passes(none, yt, &Options { cookies_browser: Some("firefox".into()), ..o }, &f("bot")), "with an account it is another matter");
    }
    fn opts() -> Options {
        Options { dir: "C:\\out".into(), height: 720, ..Default::default() }
    }
    fn args(o: Options) -> String {
        download_args("u", &o, Path::new("C:\\done.txt")).unwrap().join(" ")
    }
    fn refused(o: Options) -> &'static str {
        download_args("u", &o, Path::new("x")).unwrap_err().code
    }
    #[test]
    fn old_node_is_no_node() {
        assert!(new_enough("v22.0.0\r\n") && new_enough("v26.12.1") && !new_enough("v20.19.0") && !new_enough("") && !new_enough("x"));
    }
    #[test]
    fn urls() {
        assert_eq!(clean_url(" youtu.be/x ").as_deref(), Some("https://youtu.be/x"));
        assert!(clean_url("file:///c:/x").is_none() && clean_url("--exec calc").is_none() && clean_url("").is_none());
    }
    #[test]
    fn a_video_inside_a_playlist() {
        for u in ["https://www.youtube.com/watch?v=a&list=b&index=3", "https://www.youtube.com/watch?list=b&v=a", "https://youtu.be/a?list=b"] {
            assert!(one_video(u), "{u}");
        }
        for u in ["https://www.youtube.com/playlist?list=b", "https://www.youtube.com/watch?v=a", "https://youtu.be/a", "https://www.youtube.com/@x/videos", "https://www.youtube.com/watch?v=&list=b"] {
            assert!(!one_video(u), "{u}");
        }
    }
    #[test]
    fn a_list_of_youtube_goes_slowly() {
        let sleeps = |u: &str, o: Options| download_args(u, &o, Path::new("x")).unwrap().join(" ").split_once("--sleep-interval ").map(|s| s.1.split(' ').next().unwrap().to_string());
        let list = || Options { playlist: true, ..opts() };
        assert_eq!(sleeps("https://www.youtube.com/playlist?list=b", list()).as_deref(), Some("5"));
        assert_eq!(sleeps("https://www.youtube.com/playlist?list=b", Options { interval: 2, ..list() }).as_deref(), Some("2"));
        assert!(sleeps("https://youtu.be/a", opts()).is_none() && sleeps("https://notyoutube.com/a", list()).is_none());
    }
    #[test]
    fn names_tell_downloads_apart() {
        let a = args(Options { from: "5:00".into(), to: "6:01.5".into(), skip_done: true, ..opts() });
        assert!(a.contains("%(title).180B (5m00s-6m1.5s)%(height& [{}p]| [video])s [%(id).40B].%(ext)s") && !a.contains("--download-archive"), "{a}");
        assert!(args(Options { from: "90".into(), audio: true, ..opts() }).contains("%(title).180B (1m30s-) [%(id).40B].%(ext)s"));
        assert!(args(Options { playlist: true, audio: true, ..opts() }).contains("%(playlist_index)02d - %(title).180B.%(ext)s"));
    }
    #[test]
    fn arguments() {
        let a = download_args("https://e.com/v", &opts(), Path::new("x")).unwrap();
        assert_eq!(a[a.len() - 2..], ["--", "https://e.com/v"]);
        assert!(a.contains(&"res:720,acodec:m4a".to_string()) && a.contains(&"--no-playlist".to_string()) && a.contains(&"--embed-chapters".to_string()));
        let w = args(Options { audio: true, sound: "wav".into(), ..opts() });
        assert!(!w.contains("--embed-thumbnail") && w.contains(" -x "));
        let all = args(Options { codec: "av1".into(), format: "137".into(), subtitles: true, auto_subtitles: true, languages: "pt, x;rm".into(), chapters: "split".into(), sponsor: vec!["filler".into(), "sponsor".into(), "--exec".into()], rate: "5m".into(), interval: 3, skip_done: true, cover_file: true, description: true, ..opts() });
        for x in ["-S res:720,vcodec:av01,acodec:m4a", "-f 137+ba/137", "--sub-langs pt --embed-subs --write-auto-subs --convert-subs srt", "--split-chapters -o chapter:", "--sponsorblock-remove sponsor,filler", "-r 5M", "--sleep-interval 3 --max-sleep-interval 3", "--download-archive C:\\done.txt", "--write-thumbnail", "--write-description"] {
            assert!(all.contains(x), "{x}: {all}");
        }
        assert!(connection(&Options { client: "tv".into(), ..opts() }).contains(&"youtube:player_client=tv".to_string()));
        assert!(!connection(&Options { client: "x;y".into(), cookies_browser: Some("--x".into()), ..opts() }).iter().any(|a| a.contains("player") || a.contains("--x")));
        assert_eq!(refused(Options { from: "abc".into(), ..opts() }), "bad-trim");
        assert_eq!(refused(Options { from: "2:00".into(), to: "1:00".into(), ..opts() }), "bad-trim");
        assert_eq!(refused(Options { playlist: true, items: "1;2".into(), ..opts() }), "bad-items");
        assert_eq!(refused(Options { rate: "rápido".into(), ..opts() }), "bad-rate");
        assert_eq!(refused(Options { format: "137 --exec".into(), ..opts() }), "format");
        assert_eq!(connected(&Options { cookies_file: Some("C:\\nope\\c.txt".into()), ..opts() }).unwrap_err().code, "cookies-missing");
        assert_eq!(parse_time("1:02:03"), Some(3723.0));
    }
    #[test]
    fn progress_never_goes_back() {
        let mut p = Parser::default();
        p.push("DHP|downloading|50|100|NA|1000|5|avc1|none|NA|NA|NA|NA");
        assert_eq!((p.now.stage, p.now.percent.round()), ("video", 44.0));
        p.push("DHP|downloading|0|100|NA|NA|NA|none|opus|NA|NA|NA|NA");
        assert_eq!((p.now.stage, p.now.percent.round()), ("audio", 88.0));
        p.push("[Merger] Merging");
        p.push("DHF|C:\\out\\a.mp4");
        assert_eq!((p.now.percent.round(), p.files.len()), (97.0, 1));
        let mut l = Parser::default();
        l.push("[download] Downloading item 2 of 4");
        assert_eq!(l.now.percent, 25.0);
        l.push("DHP|short");
        l.push("[download] a: has already been recorded in the archive");
        assert_eq!(l.there, 1);
        let i = summarize(&serde_json::json!({"title": "t", "thumbnails": [{"url": "https://a/s", "width": 120}, {"url": "https://a/m", "width": 320}, {"url": "https://a/l", "width": 1280}], "formats": [{"format_id": "a", "vcodec": "none"}, {"format_id": "137", "ext": "mp4", "vcodec": "avc1.64", "width": 1920, "height": 1080, "resolution": "1920x1080", "fps": 30}]}));
        assert_eq!((i.max_height, i.formats[0].text.as_str(), i.picture_url.as_str()), (1080, "mp4 · avc1 · 1920x1080 · 30 fps", "https://a/m"));
    }
    #[test]
    fn a_part_of_the_video() {
        let o = |from: &str, to: &str| Options { from: from.into(), to: to.into(), seconds: 100.0, ..opts() };
        assert_eq!((piece(&o("", " ")), piece(&o("1:10", "")), piece(&o("", "0:30"))), (Ok(None), Ok(Some((70.0, None))), Ok(Some((0.0, Some(30.0))))));
        assert_eq!((piece(&o("1:1x", "")), piece(&o("50", "40")), piece(&o("1:40", ""))), (Err(Trim::Text), Err(Trim::Order), Err(Trim::Past)));
        // to the end, past the end, and with a length that the site does not tell
        assert_eq!([piece_length(&o("1:10", "")), piece_length(&o("1:10", "5:00")), piece_length(&o("", ""))], [Some(30.0), Some(30.0), None]);
        assert_eq!([piece_length(&Options { seconds: 0.0, ..o("10", "") }), piece_length(&Options { seconds: 0.0, ..o("10", "15") })], [None, Some(5.0)]);
        // what ffmpeg says while it cuts
        let mut p = Parser { cut: Some(60.0), ..Default::default() };
        for l in ["[download] Destination: a.mp4", "out_time_us=N/A", "speed=N/A", "frame=20", "out_time_us=30000000", "out_time=00:00:30.000000", "speed= 4.0x", "progress=continue"] {
            p.push(l);
        }
        assert_eq!((p.now.stage, p.now.percent, p.now.eta), ("file", 48.0, Some(7.5)));
        let mut p = Parser::default();
        p.push("out_time_us=30000000");
        assert_eq!(p.now.percent, 0.0);
    }
    #[test]
    fn errors_and_sums() {
        assert_eq!(classify("WARNING: x\nERROR: [youtube] a: Sign in to confirm you're not a bot").code, "bot");
        assert_eq!(classify("ERROR: Unsupported URL: x").code, "unsupported");
        assert_eq!(classify("ERROR: unable to download video data: HTTP Error 403: Forbidden").code, "refused");
        assert!(downloads().is_dir());
        for (s, code) in [("This video is unavailable", "unavailable"), ("Video unavailable. This video is private", "private"), ("This video is not available", "unavailable"), ("The uploader has not made this video available in your country", "geo"), ("Requested format is not available. Use --list-formats", "format")] {
            assert_eq!(classify(&format!("ERROR: [youtube] a: {s}")).code, code, "{s}");
        }
        // what yt-dlp 2026.12.12 said of a local server that fails in each of these ways
        for (s, code) in [
            ("[generic] Unable to download webpage: HTTP Error 503: Service Unavailable (caused by <HTTPError 503: Service Unavailable>)", "server"),
            ("[generic] Unable to download webpage: HTTP Error 401: Unauthorized (caused by <HTTPError 401: Unauthorized>)", "private"),
            ("[generic] Unable to download webpage: HTTP Error 407: Proxy Authentication Required", "gate"),
            ("[generic] Unable to download webpage: HTTP Error 511: Network Authentication Required", "gate"),
            ("[download] Got error: 300000 bytes read, 2700000 more expected. Giving up after 1 retries", "network"),
            ("[generic] Unable to download webpage: [SSL: CERTIFICATE_VERIFY_FAILED] certificate verify failed: self-signed certificate (_ssl.c:1032)", "certificate"),
            ("[generic] Unable to download webpage: Failed to establish a new connection: [WinError 10061] Nenhuma conexão pôde ser feita", "network"),
        ] {
            assert_eq!(classify(&format!("ERROR: {s}")).code, code, "{s}");
        }
        let h = "a".repeat(64);
        assert_eq!(parse_sums(&format!("{h}  yt-dlp\n{h} *yt-dlp.exe"), "yt-dlp.exe"), Some(h));
        assert_eq!(parse_sums("abc  yt-dlp.exe", "yt-dlp.exe"), None);
    }
    /// Real download from a public test clip. Run with `cargo test -- --ignored`: needs internet.
    #[test]
    #[ignore = "needs internet"]
    fn downloads_a_real_file() {
        let d = std::env::temp_dir().join(format!("dh-yt-{}", std::process::id()));
        let tools = std::env::temp_dir().join("dh-native-tools");
        std::fs::create_dir_all(&d).unwrap();
        let o = Options { dir: d.clone(), audio: true, ..opts() };
        let no = AtomicBool::new(false);
        let url = "https://test-videos.co.uk/vids/bigbuckbunny/mp4/h264/360/Big_Buck_Bunny_360_10s_1MB.mp4";
        let i = lookup(&tools, url, &o, &no).unwrap();
        println!("{i:?} engine {:?}", version(&tools.join("yt-dlp.exe")));
        let v = download(&tools, url, &Options { audio: false, height: 0, ..o.clone() }, &no, &Mutex::default()).unwrap();
        println!("{:?}", v.files);
        assert!(v.failed == 0 && v.files[0].metadata().unwrap().len() > 100_000);
        // the first public video of YouTube, 19 seconds: a refusal must at least be one we can explain
        for x in [Options { audio: false, height: 0, ..o.clone() }, o.clone()] {
            match download(&tools, "https://www.youtube.com/watch?v=jNQXAC9IVRw", &x, &no, &Mutex::default()) {
                Ok(v) => println!("YouTube: {:?} {:?}", v.files, v.files.iter().map(|f| f.metadata().map(|m| m.len()).ok()).collect::<Vec<_>>()),
                Err(e) => {
                    println!("YouTube refused: {} {}", e.code, e.detail);
                    assert_ne!(e.code, "unknown");
                }
            }
        }
        no.store(true, Relaxed);
        assert_eq!(download(&tools, url, &o, &no, &Mutex::default()).err().unwrap().code, "cancelled");
        std::fs::remove_dir_all(d).unwrap();
    }
}
