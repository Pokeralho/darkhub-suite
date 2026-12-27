//! Audio and video with ffmpeg: copied when only the container changes, else encoded on the GPU, with the CPU as the way out.
use crate::tool::{self, Live};
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

type R<T> = Result<T, String>;

pub const AUDIO: &[&str] = &["mp3", "wav", "flac", "aac", "m4a", "ogg", "oga", "opus", "wma", "aiff", "aif", "ac3", "eac3", "dts", "amr", "ape", "wv", "mka"];
pub const VIDEO: &[&str] = &["mp4", "mkv", "webm", "mov", "avi", "wmv", "flv", "ts", "m2ts", "mts", "m4v", "mpg", "mpeg", "vob", "3gp", "ogv", "asf", "f4v", "rm", "rmvb", "divx"];
/// "discord" is an MP4 that is not larger than `Options::limit`.
pub const VIDEO_OUT: &[&str] = &["discord", "mp4", "mkv", "webm", "mov", "m4v", "ts", "avi", "wmv", "flv", "gif", "mp3"];
pub const AUDIO_OUT: &[&str] = &["mp3", "flac", "wav", "m4a", "aac", "opus", "ogg", "wma", "aiff", "ac3", "alac"];

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Options {
    /// "auto" or one of `codecs`.
    pub codec: String,
    /// "fast", "balanced" or "high".
    pub preset: String,
    pub height: u32,
    pub fps: u32,
    /// "auto", "gpu" or "cpu".
    pub encoder: String,
    pub copy: bool,
    /// Low priority and a quarter of the processor left free.
    pub gentle: bool,
    pub bitrate: u32,
    pub gif_fps: u32,
    pub gif_width: u32,
    /// Megabytes that a "discord" video may have.
    pub limit: f64,
}
impl Default for Options {
    fn default() -> Self {
        Self { codec: "auto".into(), preset: "balanced".into(), height: 0, fps: 0, encoder: "auto".into(), copy: true, gentle: true, bitrate: 320, gif_fps: 15, gif_width: 480, limit: 10.0 }
    }
}

/// What a container takes. An empty copy list takes everything.
struct Target {
    video: &'static [&'static str],
    copy_video: &'static [&'static str],
    copy_audio: &'static [&'static str],
    audio: &'static str,
    subs: &'static str,
    mp4: bool,
}
fn target(t: &str) -> Option<Target> {
    let new = |video, copy_video, copy_audio, audio, subs, mp4| Some(Target { video, copy_video, copy_audio, audio, subs, mp4 });
    match t {
        "mp4" => new(&["h264", "hevc", "av1"], &["h264", "hevc", "av1", "mpeg4", "vp9"], &["aac", "mp3", "ac3", "eac3", "alac", "opus", "flac"], "aac", "mov_text", true),
        "mov" => new(&["h264", "hevc"], &["h264", "hevc", "mpeg4", "prores", "mjpeg"], &["aac", "alac", "mp3", "ac3", "pcm_s16le", "pcm_s24le"], "aac", "mov_text", true),
        "m4v" => new(&["h264", "hevc"], &["h264", "hevc"], &["aac", "ac3", "alac"], "aac", "mov_text", true),
        "mkv" => new(&["h264", "hevc", "av1"], &[], &[], "aac", "copy", false),
        "webm" => new(&["vp9", "av1"], &["vp8", "vp9", "av1"], &["opus", "vorbis"], "opus", "webvtt", false),
        "avi" => new(&["mpeg4"], &["mpeg4", "h264", "mjpeg", "msmpeg4v3"], &["mp3", "ac3", "pcm_s16le"], "mp3", "", false),
        "wmv" => new(&["wmv2"], &["wmv1", "wmv2", "wmv3", "vc1"], &["wmav1", "wmav2"], "wmav2", "", false),
        "flv" => new(&["h264"], &["h264", "flv1"], &["aac", "mp3"], "aac", "", false),
        "ts" => new(&["h264", "hevc"], &["h264", "hevc", "mpeg2video"], &["aac", "ac3", "eac3", "mp3", "mp2"], "aac", "", false),
        _ => None,
    }
}
/// The video codecs a format offers.
pub fn codecs(t: &str) -> &'static [&'static str] {
    target(t).map_or(&[], |t| t.video)
}
fn takes(list: &[&str], codec: &str) -> bool {
    list.is_empty() || list.contains(&codec)
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Video {
    index: u32,
    codec: String,
    pix: String,
    width: u32,
    height: u32,
    /// A side with an odd number of pixels, which most encoders refuse.
    odd: bool,
    fps: f64,
    cover: bool,
    hdr: bool,
}
#[derive(Debug, Default)]
pub struct Probe {
    pub seconds: f64,
    videos: Vec<Video>,
    /// Stream and codec.
    audio: Vec<(u32, String)>,
    subs: Vec<(u32, String)>,
    attachments: bool,
}
impl Probe {
    fn video(&self) -> Option<&Video> {
        self.videos.iter().find(|v| !v.cover)
    }
    pub fn size(&self) -> Option<(u32, u32)> {
        self.video().map(|v| (v.width, v.height)).filter(|s| s.0 > 0)
    }
}
/// The stream list that `ffmpeg -i` prints.
pub fn parse(text: &str) -> Probe {
    let re = |r: &str| regex::Regex::new(r).unwrap();
    let mut p = Probe::default();
    if let Some(c) = re(r"Duration:\s*(\d+):(\d+):(\d+(?:\.\d+)?)").captures(text) {
        let n = |i: usize| c[i].parse::<f64>().unwrap_or(0.0);
        p.seconds = n(1) * 3600.0 + n(2) * 60.0 + n(3);
    }
    // the pixel format follows the codec's own descriptions and has commas inside its brackets
    let (pix, size, fps) = (re(r"^[\w-]+(?: \([^)]*\))*, ([a-z0-9_]+)"), re(r", (\d{2,5}x\d{2,5})"), re(r", ([\d.]+) fps"));
    for c in re(r"Stream #0:(\d+)(?:\[[^\]]*\])?(?:\([^)]*\))?: (Video|Audio|Subtitle|Attachment): ([^\r\n]*)").captures_iter(text) {
        let index = c[1].parse().unwrap_or(0);
        let rest = &c[3];
        let codec: String = rest.chars().take_while(|c| c.is_alphanumeric() || "_-".contains(*c)).collect();
        let get = |r: &regex::Regex| r.captures(rest).map(|c| c[1].to_string()).unwrap_or_default();
        match &c[2] {
            "Video" => {
                let size = get(&size);
                let (w, h) = size.split_once('x').map_or((0, 0), |(w, h)| (w.parse().unwrap_or(0), h.parse().unwrap_or(0)));
                p.videos.push(Video { index, codec, pix: get(&pix), width: w, height: h, odd: (w | h) & 1 == 1, fps: get(&fps).parse().unwrap_or(0.0), cover: rest.contains("(attached pic)"), hdr: rest.contains("smpte2084") || rest.contains("arib-std-b67") });
            }
            "Audio" => p.audio.push((index, codec)),
            "Subtitle" => p.subs.push((index, codec)),
            _ => p.attachments = true,
        }
    }
    p
}

const HARDWARE: &[(&str, &[&str])] = &[("h264", &["h264_nvenc", "h264_amf", "h264_qsv"]), ("hevc", &["hevc_nvenc", "hevc_amf", "hevc_qsv"]), ("av1", &["av1_nvenc", "av1_amf", "av1_qsv"]), ("vp9", &["vp9_qsv"])];

/// The encoders of the graphics card that really work here: each one encodes a few frames.
pub fn hardware() -> &'static [&'static str] {
    static H: OnceLock<Vec<&str>> = OnceLock::new();
    H.get_or_init(|| {
        let Some(ff) = tool::ffmpeg() else { return vec![] };
        HARDWARE.iter().flat_map(|h| h.1).copied().filter(|e| {
            let mut c = tool::gentle(&ff);
            c.args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "color=c=black:s=640x360:r=30", "-frames:v", "5", "-pix_fmt", if e.ends_with("_qsv") { "nv12" } else { "yuv420p" }, "-c:v", e, "-f", "null", "-"]);
            tool::run(c, vec![], Duration::from_secs(20), &AtomicBool::new(false)).is_ok_and(|o| o.ok())
        }).collect()
    })
}

/// One way of doing it, tried in order.
#[derive(Debug, Clone)]
pub struct Attempt {
    /// "copy" or the encoder.
    pub how: String,
    pub gpu: bool,
    args: Vec<String>,
}
#[derive(Debug)]
pub struct Plan {
    pub ext: String,
    pub attempts: Vec<Attempt>,
    /// Subtitles of the source have no place in this format.
    pub lost: bool,
}

fn strings<const N: usize>(a: [&str; N]) -> Vec<String> {
    a.map(String::from).to_vec()
}
/// Constant quality. NVENC and x264 values were compared with VMAF on 1080p60 in the Electron edition.
fn encoder(codec: &str, enc: &str, preset: &str, threads: usize) -> Vec<String> {
    let q = match preset { "fast" => 0, "high" => 2, _ => 1 };
    let n = |v: [i32; 3]| v[q].to_string();
    let mut a = strings(["-c:v", enc]);
    let mut add = |x: &[&str]| a.extend(x.iter().map(|s| s.to_string()));
    if enc.ends_with("_nvenc") {
        add(&["-preset", ["p3", "p5", "p6"][q], "-tune", "hq", "-rc", "vbr", "-cq", &n(if codec == "av1" { [36, 34, 30] } else { [32, 30, 26] }), "-b:v", "0"]);
        if q == 2 {
            add(&["-multipass", "qres"]);
        }
    } else if enc.ends_with("_amf") {
        add(&["-quality", ["speed", "balanced", "quality"][q], "-rc", "cqp", "-qp_i", &n([26, 23, 20]), "-qp_p", &n([28, 25, 22])]);
        if codec != "av1" {
            add(&["-qp_b", &n([30, 27, 24])]);
        }
    } else if enc.ends_with("_qsv") {
        add(&["-preset", ["veryfast", "medium", "slower"][q], "-global_quality", &n([26, 23, 20])]);
    } else {
        match enc {
            "libx264" => add(&["-preset", ["veryfast", "fast", "medium"][q], "-crf", &n([23, 22, 19])]),
            "libx265" => add(&["-preset", ["veryfast", "fast", "medium"][q], "-crf", &n([27, 25, 22]), "-x265-params", &if threads > 0 { format!("log-level=error:pools={threads}") } else { "log-level=error".into() }]),
            "libaom-av1" => add(&["-cpu-used", &n([8, 6, 4]), "-crf", &n([36, 32, 28]), "-b:v", "0", "-row-mt", "1", "-tiles", "2x2"]),
            "libvpx-vp9" => add(&["-deadline", "good", "-cpu-used", &n([6, 4, 2]), "-crf", &n([34, 32, 28]), "-b:v", "0", "-row-mt", "1", "-tile-columns", "2"]),
            "mpeg4" => add(&["-vtag", "XVID", "-qscale:v", &n([3, 3, 2])]),
            _ => add(&["-qscale:v", &n([4, 4, 2])]),
        }
        if threads > 0 && enc != "libx265" {
            add(&["-threads", &threads.to_string()]);
        }
    }
    a
}
/// What comes after `-c:a:N`.
fn sound(codec: &str, kbps: u32) -> Vec<String> {
    let (enc, max) = match codec {
        "opus" => ("libopus", 256),
        "mp3" => ("libmp3lame", 320),
        "wmav2" => ("wmav2", 320),
        c => (c, 320),
    };
    vec![enc.into(), "-b:a".into(), format!("{}k", kbps.min(max))]
}

/// What fits in `bytes`: kbit/s of picture and of sound, how much of each side stays, and frames per second. `None`: too long for them.
fn budget(v: &Video, seconds: f64, sound: bool, bytes: f64) -> Option<(f64, f64, f64, f64)> {
    let all = bytes * 0.96 * 8.0 / 1000.0 / seconds;
    let ear = match all { _ if !sound => 0.0, 700.0.. => 128.0, 350.0.. => 96.0, _ => 64.0 };
    let eye = (all - ear).min(9000.0);
    if seconds <= 0.0 || eye < 120.0 {
        return None;
    }
    // sixty frames take almost twice the bits of thirty, and with less than this for each pixel the picture falls to squares
    let fps = if v.fps > 31.0 && eye < 3000.0 { 30.0 } else { v.fps.max(1.0) };
    let side = (eye * 1000.0 / fps / 0.04 / (f64::from(v.width) * f64::from(v.height)).max(1.0)).sqrt();
    Some((eye, ear, side.min(1.0), fps))
}
/// From HDR to the colours of a common screen. Some recorders only write the curve, and without the rest zscale refuses the video.
const TONE: &str = "setparams=color_primaries=bt2020:colorspace=bt2020nc,zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv";
/// H.264 and AAC, which every chat plays by itself, of at most `o.limit`. Without the place and the names a phone writes in its videos.
fn small(file: &Path, p: &Probe, o: &Options, threads: usize) -> R<Plan> {
    let (v, sound) = (p.video().ok_or("no-video")?, p.audio.first());
    let bytes = o.limit * 1e6;
    let mut a = vec!["-i".to_string(), file.display().to_string(), "-map".into(), format!("0:{}", v.index)];
    a.extend(sound.iter().flat_map(|s| ["-map".to_string(), format!("0:{}", s.0)]));
    let ready = v.codec == "h264" && v.pix.starts_with("yuv420p") && sound.is_none_or(|s| s.1 == "aac") && file.metadata().is_ok_and(|m| m.len() as f64 <= bytes);
    if ready && o.copy {
        a.extend(strings(["-c", "copy"]));
    } else {
        let (eye, ear, side, fps) = budget(v, p.seconds, sound.is_some(), bytes).ok_or("too-long")?;
        let mut f = vec![];
        if fps < v.fps {
            f.push(format!("fps={fps}"));
        }
        // of the frame as it comes, already turned: a phone video lies on its side in the file
        f.push(format!("scale=trunc(iw*{side:.4}/2)*2:trunc(ih*{side:.4}/2)*2:flags=lanczos"));
        if v.hdr {
            f.push(TONE.into());
        }
        let speed = match o.preset.as_str() { "fast" => "veryfast", "high" => "slow", _ => "medium" };
        a.extend(["-vf", &f.join(","), "-c:v", "libx264", "-preset", speed, "-b:v", &format!("{eye:.0}k"), "-maxrate", &format!("{:.0}k", eye * 1.5), "-bufsize", &format!("{:.0}k", eye * 2.0), "-pix_fmt", "yuv420p"].map(String::from));
        if threads > 0 {
            a.extend(["-threads".into(), threads.to_string()]);
        }
        if sound.is_some() {
            a.extend(["-c:a", "aac", "-ac", "2", "-b:a", &format!("{ear:.0}k")].map(String::from));
        }
    }
    a.extend(strings(["-movflags", "+faststart", "-map_metadata", "-1", "-map_chapters", "-1"]));
    Ok(Plan { ext: "mp4".into(), lost: false, attempts: vec![Attempt { how: if ready && o.copy { "copy" } else { "libx264" }.into(), gpu: false, args: a }] })
}

/// Everything before the output file. `hw`: the encoders that work.
pub fn plan(file: &Path, p: &Probe, to: &str, o: &Options, hw: &[&str]) -> R<Plan> {
    let threads = if o.gentle { (std::thread::available_parallelism().map_or(2, |n| n.get()) * 3 / 4).max(2) } else { 0 };
    let from = tool::ext(file);
    let input = vec!["-i".to_string(), file.display().to_string()];
    let map = |i: u32| ["-map".to_string(), format!("0:{i}")];
    let one = |how: &str, args, ext: &str| Ok(Plan { ext: ext.into(), lost: false, attempts: vec![Attempt { how: how.into(), gpu: false, args }] });

    if AUDIO_OUT.contains(&to) {
        let (index, codec) = p.audio.first().ok_or("no-audio")?;
        let kbps = o.bitrate.clamp(32, 512);
        let copies: &[&str] = match to {
            "wav" => &["pcm_s16le"],
            "aiff" => &["pcm_s16be"],
            "m4a" => &["aac", "alac"],
            "ogg" => &["vorbis", "opus"],
            "wma" => &["wmav2"],
            _ => &[to],
        };
        let copy = o.copy && from != to && copies.contains(&codec.as_str());
        let mut a = [input, map(*index).to_vec()].concat();
        // the cover goes along where the format has a place for it
        let cover = p.videos.iter().find(|v| v.cover && ["mjpeg", "png"].contains(&v.codec.as_str())).filter(|_| ["mp3", "flac", "m4a", "alac"].contains(&to));
        match cover {
            Some(v) => a.extend(map(v.index).into_iter().chain(strings(["-c:v", "copy", "-disposition:v:0", "attached_pic"]))),
            None => a.push("-vn".into()),
        }
        a.extend(strings(["-sn", "-dn", "-map_metadata", "0", "-c:a"]));
        a.extend(if copy {
            strings(["copy"])
        } else {
            match to {
                "wav" => strings(["pcm_s16le"]),
                "aiff" => strings(["pcm_s16be"]),
                "flac" => strings(["flac", "-compression_level", "8"]),
                "alac" => strings(["alac"]),
                // by quality: a bitrate that mono or a low sample rate cannot have makes Vorbis refuse the file
                "ogg" => vec!["libvorbis".into(), "-q:a".into(), match kbps { ..=128 => "4", ..=192 => "6", ..=256 => "8", _ => "9" }.into()],
                "ac3" => vec!["ac3".into(), "-b:a".into(), format!("{}k", if o.bitrate == 320 { 448 } else { kbps })],
                "m4a" | "aac" => sound("aac", kbps),
                "wma" => sound("wmav2", kbps),
                t => sound(t, kbps),
            }
        });
        match to {
            "aac" => a.extend(strings(["-f", "adts"])),
            "mp3" => a.extend(strings(["-id3v2_version", "3"])),
            "aiff" => a.extend(strings(["-write_id3v2", "1"])),
            _ => {}
        }
        return one(if copy { "copy" } else { "" }, a, if to == "alac" { "m4a" } else { to });
    }

    if to == "discord" {
        return small(file, p, o, threads);
    }
    let v = p.video().ok_or("no-video")?;
    if to == "gif" {
        // never wider than the video, nor with more frames than it has
        let fps = if v.fps > 0.0 { v.fps.min(f64::from(o.gif_fps.max(1))) } else { f64::from(o.gif_fps.max(1)) };
        let tone = if v.hdr { format!("{TONE},format=yuv444p,") } else { String::new() };
        let f = format!("fps={fps},scale='min({},iw)':-2:flags=lanczos,{tone}split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle", o.gif_width.max(16));
        let mut a = [input, map(v.index).to_vec(), strings(["-an", "-sn", "-dn", "-vf", &f])].concat();
        if threads > 0 {
            a.extend(["-threads".into(), threads.to_string()]);
        }
        return one("gif", a, "gif");
    }
    let t = target(to).ok_or("format")?;
    let scale = if o.height > 0 && v.height > o.height { o.height } else { 0 };
    let fps = o.fps > 0 && v.fps > f64::from(o.fps) + 0.5;
    let wanted = Some(o.codec.as_str()).filter(|c| t.video.contains(c));

    let mut maps = map(v.index).to_vec();
    let mut tail = vec![];
    for (i, (index, codec)) in p.audio.iter().enumerate() {
        maps.extend(map(*index));
        tail.push(format!("-c:a:{i}"));
        if o.copy && takes(t.copy_audio, codec) {
            tail.push("copy".into());
        } else {
            let mut s = sound(t.audio, 192);
            s[1] = format!("-b:a:{i}");
            tail.extend(s);
        }
    }
    let text = ["subrip", "srt", "ass", "ssa", "mov_text", "webvtt", "text"];
    let subs = p.subs.iter().filter(|s| t.subs == "copy" || (!t.subs.is_empty() && text.contains(&s.1.as_str()))).collect::<Vec<_>>();
    let lost = subs.len() < p.subs.len();
    for (i, (index, codec)) in subs.into_iter().enumerate() {
        maps.extend(map(*index));
        // Matroska has no place for MP4 subtitles as they are
        tail.extend([format!("-c:s:{i}"), if codec == "mov_text" && t.subs == "copy" { "srt" } else { t.subs }.into()]);
    }
    if t.subs == "copy" && p.attachments {
        maps.extend(strings(["-map", "0:t?"]));
        tail.extend(strings(["-c:t", "copy"]));
    }
    if t.mp4 {
        tail.extend(strings(["-movflags", "+faststart"]));
    }
    tail.extend(strings(["-map_metadata", "0", "-map_chapters", "0"]));
    let tag = |c: &str| if c == "hevc" && t.mp4 { strings(["-tag:v", "hvc1"]) } else { vec![] };

    let mut attempts = vec![];
    if o.copy && from != to && scale == 0 && !fps && takes(t.copy_video, &v.codec) && wanted.is_none_or(|w| w == v.codec) {
        attempts.push(Attempt { how: "copy".into(), gpu: false, args: [input.clone(), maps.clone(), strings(["-c:v", "copy"]), tag(&v.codec), tail.clone()].concat() });
    }
    let find = |codec: &str| (o.encoder != "cpu").then(|| HARDWARE.iter().find(|h| h.0 == codec)?.1.iter().copied().find(|e| hw.contains(e))).flatten();
    let codec = match wanted {
        Some(w) => w,
        // on a card that encodes it, AV1 is faster than VP9 and smaller
        None if to == "webm" && find("av1").is_some() => "av1",
        // H.264 has no HDR: the colours would come out washed
        None if v.hdr && t.video.contains(&"hevc") => "hevc",
        None => t.video[0],
    };
    let ten = v.pix.starts_with("yuv420p10") || v.pix == "p010le";
    let keep_ten = ten && ["hevc", "av1"].contains(&codec);
    let tone = v.hdr && !keep_ten;
    // the card gives an odd side back rounded up, with a line that is not of the picture
    let decodes = !v.odd && ["h264", "hevc", "vp8", "vp9", "av1", "mpeg1video", "mpeg2video", "mpeg4", "vc1", "mjpeg"].contains(&v.codec.as_str());
    let mut add = |enc: &str, gpu: bool, accel: Option<&str>, stays: bool| {
        let mut a = vec![];
        if let Some(h) = accel {
            a.extend(strings(["-hwaccel", h]));
        }
        if stays {
            a.extend(strings(["-hwaccel_output_format", "cuda"]));
        }
        a.extend(input.iter().chain(&maps).cloned());
        let mut f = vec![];
        if fps {
            f.push(format!("fps={}", o.fps));
        }
        if scale > 0 {
            f.push(if stays { format!("scale_cuda=-2:{scale}") } else { format!("scale=-2:{scale}:flags=lanczos") });
        }
        if v.odd && scale == 0 {
            f.push("crop=trunc(iw/2)*2:trunc(ih/2)*2".into());
        }
        if tone {
            f.push(TONE.into());
        }
        if !f.is_empty() {
            a.extend(["-vf".into(), f.join(",")]);
        }
        a.extend(encoder(codec, enc, &o.preset, if gpu { 0 } else { threads }));
        if !stays {
            a.extend(strings(["-pix_fmt", match (keep_ten, gpu) { (true, true) => "p010le", (true, false) => "yuv420p10le", (false, true) if enc.ends_with("_qsv") => "nv12", _ => "yuv420p" }]));
        }
        a.extend(tag(codec));
        a.extend(tail.iter().cloned());
        attempts.push(Attempt { how: enc.into(), gpu, args: a });
    };
    let card = find(codec);
    if let Some(e) = card {
        if e.ends_with("_nvenc") {
            // decoded, scaled and encoded without leaving the card
            if decodes && !tone && (["yuv420p", "yuvj420p", "nv12"].contains(&v.pix.as_str()) || keep_ten) {
                add(e, true, Some("cuda"), true);
            }
            add(e, true, decodes.then_some("cuda"), false);
        } else {
            add(e, true, (!v.odd).then_some("d3d11va"), false);
        }
    }
    if o.encoder != "gpu" || card.is_none() {
        let e = match codec { "h264" => "libx264", "hevc" => "libx265", "av1" => "libaom-av1", "vp9" => "libvpx-vp9", c => c };
        add(e, false, None, false);
    }
    Ok(Plan { ext: to.into(), attempts, lost })
}

/// Seconds done and speed, from the last block of `-progress`.
fn progress(text: &str) -> Option<(f64, f64)> {
    let last = |k: &str| text.lines().rev().find_map(|l| l.strip_prefix(k)).map(str::trim);
    Some((last("out_time_us=")?.parse::<f64>().ok()? / 1e6, last("speed=").and_then(|s| s.trim_end_matches('x').parse().ok()).unwrap_or(0.0)))
}

pub fn probe(file: &Path, cancel: &AtomicBool) -> R<Probe> {
    let mut c = tool::gentle(&tool::ffmpeg().ok_or("ffmpeg?")?);
    c.args(["-hide_banner", "-nostdin", "-i"]).arg(file);
    let o = tool::run(c, vec![], Duration::from_secs(60), cancel)?;
    let p = parse(&o.stderr);
    if p.videos.is_empty() && p.audio.is_empty() { Err(tool::last_lines(&o.stderr, 1)) } else { Ok(p) }
}
/// What a list shows of a file: how long it is and a picture of at most `side` points, a frame or the cover of a song.
pub fn look(file: &Path, side: u32, cancel: &AtomicBool) -> R<(Probe, Option<image::DynamicImage>)> {
    let ff = tool::ffmpeg().ok_or("ffmpeg?")?;
    let (mut p, mut picture) = (Probe::default(), None);
    // two seconds in, because many videos start black; covers and very short ones have only the beginning
    for at in ["2", "0"] {
        let mut c = tool::gentle(&ff);
        c.args(["-hide_banner", "-nostdin", "-ss", at, "-i"]).arg(file);
        c.args(["-an", "-sn", "-dn", "-frames:v", "1", "-vf", &format!("scale='min({side},iw)':'min({side},ih)':force_original_aspect_ratio=decrease"), "-c:v", "png", "-f", "image2pipe", "-"]);
        let o = tool::run(c, vec![], Duration::from_secs(60), cancel)?;
        p = parse(&o.stderr);
        if p.videos.is_empty() && p.audio.is_empty() {
            return Err(tool::last_lines(&o.stderr, 1));
        }
        picture = image::load_from_memory(&o.stdout).ok();
        if picture.is_some() || p.videos.is_empty() {
            break;
        }
    }
    Ok((p, picture))
}
/// One file, whole, into `dir`: what was made, how, and whether subtitles stayed out.
pub fn convert(file: &Path, to: &str, o: &Options, hw: &[&str], dir: &Path, cancel: &AtomicBool, mut tell: impl FnMut(&Attempt, Option<f32>, f64) + Send) -> R<(std::path::PathBuf, Attempt, bool)> {
    let p = probe(file, cancel)?;
    let mut now = o.clone();
    loop {
        let plan = plan(file, &p, to, &now, hw)?;
        let out = dir.join(format!("out.{}", plan.ext));
        let how = run(&plan, p.seconds, &out, o.gentle, cancel, &mut tell)?;
        let part = out.metadata().map_or(0.0, |m| m.len() as f64) / (o.limit * 1e6);
        if to != "discord" || part <= 1.0 {
            return Ok((out, how, plan.lost));
        }
        // the encoder missed: again with less, until it fits or is too little for a picture
        now.limit *= 0.95 / part;
    }
}

/// Runs the attempts until one works. `tell(how, on the GPU, fraction, speed)`.
pub fn run(plan: &Plan, seconds: f64, out: &Path, gentle: bool, cancel: &AtomicBool, mut tell: impl FnMut(&Attempt, Option<f32>, f64) + Send) -> R<Attempt> {
    let ff = tool::ffmpeg().ok_or("ffmpeg?")?;
    let mut why = String::new();
    for a in &plan.attempts {
        let mut c = if gentle { tool::gentle(&ff) } else { dh_core::proc::for_user(&ff) };
        c.args(["-hide_banner", "-nostdin", "-y"]).args(&a.args).args(["-progress", "pipe:1", "-nostats", "-loglevel", "error"]).arg(out);
        let live = Live::default();
        let stop = AtomicBool::new(false);
        tell(a, None, 0.0);
        let r = std::thread::scope(|s| {
            s.spawn(|| {
                while !stop.load(Relaxed) {
                    std::thread::sleep(Duration::from_millis(200));
                    let mut b = live[0].lock().unwrap_or_else(|e| e.into_inner());
                    let text = String::from_utf8_lossy(&b).into_owned();
                    if text.contains("progress=") {
                        b.clear();
                    }
                    drop(b);
                    if let Some((at, speed)) = progress(&text) {
                        tell(a, (seconds > 0.0).then(|| (at / seconds).min(0.995) as f32), speed);
                    }
                }
            });
            let r = tool::run_live(c, vec![], Duration::from_secs(24 * 3600), cancel, 1 << 20, &live);
            stop.store(true, Relaxed);
            r
        });
        if r? == Some(0) {
            return Ok(a.clone());
        }
        why = tool::last_lines(&String::from_utf8_lossy(&live[1].lock().unwrap_or_else(|e| e.into_inner())), 3);
        let _ = std::fs::remove_file(out);
    }
    Err(why)
}

#[cfg(test)]
mod tests {
    use super::*;
    const TEXT: &str = "Input #0, matroska,webm, from 'a.mkv':\n  Duration: 00:01:30.50, start: 0.000000, bitrate: 1 kb/s\n  Stream #0:0(eng): Video: hevc (Main 10), yuv420p10le(tv, bt2020nc/bt2020/smpte2084), 3840x2160 [SAR 1:1 DAR 16:9], 59.94 fps, 59.94 tbr (default)\n  Stream #0:1(por): Audio: opus, 48000 Hz, stereo, fltp\n  Stream #0:2: Audio: dts (DTS), 48000 Hz, 5.1(side)\n  Stream #0:3(por): Subtitle: subrip\n  Stream #0:4: Subtitle: hdmv_pgs_subtitle\n  Stream #0:5: Video: mjpeg (Baseline), yuvj420p(pc), 600x600, 90k tbr (attached pic)\n  Stream #0:6: Attachment: ttf\n";
    fn say(p: &Plan) -> Vec<String> {
        p.attempts.iter().map(|a| a.args.join(" ")).collect()
    }
    #[test]
    fn reads_and_plans() {
        let p = parse(TEXT);
        let v = p.video().unwrap();
        assert_eq!((p.seconds, v.codec.as_str(), v.pix.as_str(), v.height, v.fps, v.hdr), (90.5, "hevc", "yuv420p10le", 2160, 59.94, true));
        assert_eq!((p.audio.len(), p.subs.len(), p.videos.len(), p.attachments), (2, 2, 2, true));
        let f = Path::new("a.mkv");
        let nv = ["h264_nvenc", "hevc_nvenc", "av1_nvenc"];
        let o = Options::default();
        // only the container changes: copied, with the encoders ready in case it fails
        let m = say(&plan(f, &p, "mp4", &o, &nv).unwrap());
        assert!(m[0].contains("-c:v copy -tag:v hvc1 -c:a:0 copy -c:a:1 aac -b:a:1 192k -c:s:0 mov_text -movflags +faststart"), "{}", m[0]);
        assert!(!m[0].contains("0:4") && !m[0].contains("0:5"));
        assert!(m[1].starts_with("-hwaccel cuda -hwaccel_output_format cuda") && m[1].contains("hevc_nvenc") && m[3].contains("libx265"), "{m:?}");
        let small = say(&plan(f, &p, "mp4", &Options { height: 1080, fps: 30, codec: "h264".into(), ..o.clone() }, &nv).unwrap());
        assert!(small[0].contains("-vf fps=30,scale=-2:1080:flags=lanczos") && small[0].contains("-pix_fmt yuv420p"), "{small:?}");
        assert_eq!(plan(f, &p, "mp4", &Options { encoder: "cpu".into(), copy: false, ..o.clone() }, &nv).unwrap().attempts.len(), 1);
        assert!(plan(f, &p, "webm", &Options { copy: false, ..o.clone() }, &nv).unwrap().attempts[0].how == "av1_nvenc");
        assert!(plan(f, &p, "webm", &Options { copy: false, ..o.clone() }, &[]).unwrap().attempts[0].how == "libvpx-vp9");
        let a = plan(f, &p, "opus", &o, &[]).unwrap();
        assert!(a.attempts[0].how == "copy" && a.attempts[0].args.contains(&"-vn".to_string()));
        assert!(say(&plan(f, &p, "alac", &o, &[]).unwrap())[0].contains("0:5 -c:v copy -disposition:v:0 attached_pic"));
        assert!(plan(f, &p, "avi", &o, &[]).unwrap().lost, "the screen says that the subtitles stayed out");
        assert_eq!(plan(f, &Probe::default(), "mp4", &o, &[]).unwrap_err(), "no-video");
        // the colours of HDR are only left as they are where there is place for them
        for (to, codec, tones) in [("mp4", "", false), ("mp4", "h264", true), ("avi", "", true), ("gif", "", true), ("webm", "vp9", true)] {
            let l = say(&plan(f, &p, to, &Options { copy: false, codec: codec.into(), ..o.clone() }, &nv).unwrap());
            assert!(l.iter().all(|a| a.contains("tonemap=hable") == tones), "{to} {codec}: {l:?}");
        }
        // 10 MB for a minute and a half: thirty frames of a smaller picture, with the colours of a common screen
        let s = say(&plan(f, &p, "discord", &o, &nv).unwrap());
        assert!(s.len() == 1 && s[0].contains("fps=30,scale=trunc(iw*0.26") && s[0].contains("tonemap=hable") && s[0].contains("-b:v 721k") && s[0].contains("-b:a 128k -movflags +faststart -map_metadata -1"), "{s:?}");
        assert_eq!(plan(f, &Probe { seconds: 4000.0, ..parse(TEXT) }, "discord", &o, &nv).unwrap_err(), "too-long");
        // a short clip of a game stays as smooth and as large as it is
        let game = Video { width: 1920, height: 1080, fps: 60.0, ..Default::default() };
        assert_eq!(budget(&game, 10.0, true, 1e7).map(|b| (b.2, b.3)), Some((1.0, 60.0)));
        assert!(budget(&game, 0.0, true, 1e7).is_none());
        assert_eq!(progress("out_time_us=1\nspeed=1x\nprogress=continue\nout_time_us=2500000\nspeed=3.5x\nprogress=end\n"), Some((2.5, 3.5)));
        assert_eq!(progress("out_time_us=N/A\n"), None);
    }
    /// White paper in HDR is about 200 nits, half of the way in the file: left as it is, it would come out grey.
    #[test]
    fn hdr_becomes_the_colours_of_a_common_screen() {
        let t = tool::Temp::new().unwrap();
        let no = AtomicBool::new(false);
        // the second one only says its curve
        for (name, all) in [("a.mkv", true), ("b.mkv", false)] {
            let mut a = vec!["-f", "lavfi", "-i", "color=c=0x949494:d=0.5:s=320x180:r=10", "-pix_fmt", "yuv420p10le", "-c:v", "ffv1", "-color_trc", "smpte2084"];
            if all {
                a.extend(["-color_primaries", "bt2020", "-colorspace", "bt2020nc"]);
            }
            make(&t.0, &[&a[..], &[name]].concat());
            let f = t.0.join(name);
            let p = probe(&f, &no).unwrap();
            assert!(p.video().unwrap().hdr);
            for to in ["gif", "avi", "mp4"] {
                let o = Options { copy: false, codec: "h264".into(), encoder: "cpu".into(), ..Default::default() };
                let out = t.0.join(format!("{name}.{to}"));
                run(&plan(&f, &p, to, &o, &[]).unwrap(), 0.5, &out, false, &no, |_, _, _| {}).unwrap_or_else(|e| panic!("{name} {to}: {e}"));
                let grey = look(&out, 64, &no).unwrap().1.unwrap().to_rgb8().get_pixel(20, 20).0;
                assert!(grey.iter().all(|c| *c > 165), "{name} {to}: {grey:?}");
            }
        }
    }
    fn make(dir: &Path, a: &[&str]) {
        let mut c = tool::gentle(&tool::ffmpeg().unwrap());
        c.current_dir(dir).args(["-y", "-loglevel", "error"]).args(a);
        let o = tool::run(c, vec![], Duration::from_secs(60), &AtomicBool::new(false)).unwrap();
        assert!(o.ok(), "{}", o.why());
    }
    /// Noise does not compress: the first try is too large, and the next one is not.
    #[test]
    fn a_video_for_a_chat_never_passes_the_limit() {
        let no = AtomicBool::new(false);
        let t = tool::Temp::new().unwrap();
        make(&t.0, &["-f", "lavfi", "-i", "nullsrc=s=640x360:r=60:d=4,geq=random(1)*255:128:128", "-f", "lavfi", "-i", "sine=d=4", "-c:v", "libx264", "-preset", "ultrafast", "-c:a", "aac", "-metadata", "location=-23.5-046.6/", "clip.mp4"]);
        let f = t.0.join("clip.mp4");
        assert!(f.metadata().unwrap().len() > 2_000_000);
        let o = Options { limit: 0.4, preset: "fast".into(), ..Default::default() };
        let seen = std::sync::Mutex::new(vec![]);
        let (out, how, _) = convert(&f, "discord", &o, &[], &t.0, &no, |_, part, _| seen.lock().unwrap().extend(part)).unwrap();
        let p = probe(&out, &no).unwrap();
        println!("{} bytes, {:?}", out.metadata().unwrap().len(), p.size());
        assert!(out.metadata().unwrap().len() <= 400_000 && how.how == "libx264");
        assert!(p.video().unwrap().codec == "h264" && p.audio[0].1 == "aac" && (p.seconds - 4.0).abs() < 0.3 && p.size().unwrap().0 <= 640);
        assert!(seen.into_inner().unwrap().iter().all(|p| (0.0..1.0).contains(p)));
        // one that already fits is only copied, without the place where it was taken
        std::fs::copy(&out, t.0.join("small.mp4")).unwrap();
        assert_eq!(convert(&t.0.join("small.mp4"), "discord", &o, &[], &t.0, &no, |_, _, _| {}).unwrap().1.how, "copy");
        // what the list shows, also of a song with a cover and of a video shorter than the place of the picture
        let (p, i) = look(&f, 200, &no).unwrap();
        assert_eq!((p.size(), i.map(|i| (i.width(), i.height()))), (Some((640, 360)), Some((200, 113))));
        make(&t.0, &["-f", "lavfi", "-i", "sine=d=1", "a.wav"]);
        make(&t.0, &["-f", "lavfi", "-i", "testsrc=s=64x64:d=0.1", "-frames:v", "1", "a.jpg"]);
        make(&t.0, &["-i", "a.wav", "-i", "a.jpg", "-map", "0", "-map", "1", "-c:v", "copy", "-disposition:v", "attached_pic", "song.flac"]);
        for (name, there) in [("song.flac", true), ("a.wav", false)] {
            let (p, i) = look(&t.0.join(name), 200, &no).unwrap();
            assert!((p.seconds - 1.0).abs() < 0.1 && p.size().is_none() && i.is_some() == there, "{name}");
        }
        assert!(look(&t.0.join("nope.mp4"), 200, &no).is_err());
        // cancelled in the middle
        let stop = AtomicBool::new(false);
        let e = convert(&f, "webm", &Options { copy: false, encoder: "cpu".into(), preset: "high".into(), ..Default::default() }, &[], &t.0, &stop, |_, _, _| stop.store(true, Relaxed)).unwrap_err();
        assert_eq!(e, "cancelled");
    }
    /// Every output format, with the real ffmpeg, from a small video with sound, subtitles and a cover.
    #[test]
    fn every_format_works() {
        let no = AtomicBool::new(false);
        let t = tool::Temp::new().unwrap();
        let ff = |a: &[&str]| make(&t.0, a);
        std::fs::write(t.0.join("s.srt"), "1\n00:00:00,100 --> 00:00:00,800\nOlá\n").unwrap();
        ff(&["-f", "lavfi", "-i", "testsrc=s=320x240:r=30:d=1", "-f", "lavfi", "-i", "sine=d=1", "-i", "s.srt", "-c:v", "libx264", "-c:a", "aac", "-c:s", "srt", "-metadata", "title=Olá", "in.mkv"]);
        ff(&["-f", "lavfi", "-i", "sine=d=1", "a.wav"]);
        ff(&["-f", "lavfi", "-i", "testsrc=s=64x64:d=0.1", "-frames:v", "1", "a.jpg"]);
        ff(&["-i", "a.wav", "-i", "a.jpg", "-map", "0", "-map", "1", "-c:v", "copy", "-disposition:v", "attached_pic", "song.flac"]);
        ff(&["-f", "lavfi", "-i", "sine=d=1:r=8000", "voice.wav"]);
        let voice = t.0.join("voice.wav");
        for to in AUDIO_OUT {
            let p = probe(&voice, &no).unwrap();
            let pl = plan(&voice, &p, to, &Options { copy: false, bitrate: 320, ..Default::default() }, &[]).unwrap();
            let out = t.0.join(format!("voice2.{}", pl.ext));
            run(&pl, p.seconds, &out, true, &no, |_, _, _| {}).unwrap_or_else(|e| panic!("voice {to}: {e}"));
            assert!(!probe(&out, &no).unwrap().audio.is_empty(), "{to}");
        }
        ff(&["-f", "lavfi", "-i", "testsrc=s=321x241:r=30:d=1", "-c:v", "libvpx", "odd.webm"]);
        let odd = t.0.join("odd.webm");
        let p = probe(&odd, &no).unwrap();
        for encoder in ["cpu", "auto"] {
            let pl = plan(&odd, &p, "mp4", &Options { encoder: encoder.into(), ..Default::default() }, hardware()).unwrap();
            let out = t.0.join("odd.mp4");
            let a = run(&pl, p.seconds, &out, true, &no, |_, _, _| {}).unwrap();
            assert_eq!((a.how, probe(&out, &no).unwrap().video().unwrap().height), (pl.attempts[0].how.clone(), 240));
        }
        let hw = hardware();
        println!("hardware: {hw:?}");
        for (src, list) in [("in.mkv", VIDEO_OUT), ("song.flac", AUDIO_OUT)] {
            let f = t.0.join(src);
            let p = probe(&f, &no).unwrap();
            for to in list {
                for o in [Options::default(), Options { copy: false, height: 120, fps: 24, encoder: "cpu".into(), preset: "fast".into(), ..Default::default() }] {
                    let pl = plan(&f, &p, to, &o, hw).unwrap();
                    let out = t.0.join(format!("out.{}", pl.ext));
                    let a = run(&pl, p.seconds, &out, true, &no, |_, _, _| {}).unwrap_or_else(|e| panic!("{src} {to}: {e}"));
                    let q = probe(&out, &no).unwrap();
                    println!("{to}: {} ({}) {:?}", a.how, pl.attempts[0].how, q.video().map(|v| (&v.codec, v.height, v.fps)));
                    // AVI refuses H.264 without all its times, and is encoded then
                    assert!(a.how == pl.attempts[0].how || *to == "avi", "{to}: the first way must work");
                    assert_eq!(q.video().is_some(), VIDEO_OUT.contains(to) && *to != "mp3", "{to}");
                    assert_eq!(q.audio.is_empty(), *to == "gif", "{to}");
                    assert!((q.seconds - 1.0).abs() < 0.3 || *to == "aac", "{to}: {} s", q.seconds); // bare AAC has no duration to read
                    if src == "song.flac" {
                        assert_eq!(q.videos.len(), usize::from(["mp3", "flac", "m4a", "alac"].contains(to)), "{to} cover");
                    } else if ["mp4", "mkv", "mov", "webm"].contains(to) {
                        assert_eq!(q.subs.len(), 1, "{to} subtitles");
                    }
                }
            }
        }
    }
}
