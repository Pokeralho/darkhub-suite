//! The ffmpeg that comes with DarkHub: which encoder really works here, what a file is, and work with a beginning and an end.
use crate::{R, Say, lock, say};
use dh_core::{proc, sys, user};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub fn exe() -> R<PathBuf> {
    sys::bundled("node_modules/ffmpeg-static/ffmpeg.exe").ok_or_else(|| say!("O ffmpeg do DarkHub não está na pasta. Um antivírus pode ter apagado; reinstalar o DarkHub traz de volta.", "The ffmpeg of DarkHub is not in its folder. An antivirus may have deleted it; reinstalling DarkHub brings it back."))
}
/// Hidden, below normal priority and without the rights of an administrator.
pub fn command() -> R<Command> {
    // opened with the password of another account, the person at the desktop could not reach the folders of that account
    let exe = exe()?;
    let mut c = if user::is_at_desktop() { proc::for_user(exe) } else { proc::hidden(exe) };
    proc::gentle(&mut c);
    c.arg("-hide_banner");
    Ok(c)
}

pub struct Out {
    pub ok: bool,
    pub stdout: Vec<u8>,
    pub stderr: String,
}
pub fn last_line(s: &str) -> String {
    s.lines().map(str::trim).rfind(|l| !l.is_empty() && !l.starts_with("Conversion failed")).unwrap_or("ffmpeg").chars().take(300).collect()
}
pub fn cancelled() -> Say {
    say!("Cancelado.", "Cancelled.")
}
/// Runs to the end. `tell`: seconds done, for a command with `-progress pipe:1`.
pub fn run(mut c: Command, limit: Duration, cancel: &AtomicBool, mut tell: impl FnMut(f64)) -> R<Out> {
    let mut kid = proc::start(&mut c)?;
    let _group = proc::Group::new(&kid);
    drop(kid.stdin.take());
    let kept: Arc<[Mutex<Vec<u8>>; 2]> = Arc::default();
    let pipes: [Box<dyn Read + Send>; 2] = [Box::new(kid.stdout.take().expect("piped")), Box::new(kid.stderr.take().expect("piped"))];
    let readers: Vec<_> = pipes.into_iter().enumerate().map(|(n, mut r)| {
        let kept = kept.clone();
        std::thread::spawn(move || {
            let mut b = [0; 1 << 15];
            while let Ok(k @ 1..) = r.read(&mut b) {
                let mut v = lock(&kept[n]);
                if v.len() < 64 << 20 {
                    v.extend_from_slice(&b[..k]);
                }
            }
        })
    }).collect();
    let (t, mut done) = (Instant::now(), -1.0);
    let ended = loop {
        if let Some(code) = kid.try_wait()? {
            break Ok(code == 0);
        }
        if cancel.load(Relaxed) {
            break Err(cancelled());
        }
        if t.elapsed() > limit {
            break Err(say!("O ffmpeg demorou demais e foi parado.", "ffmpeg took too long and was stopped."));
        }
        let at = {
            let v = lock(&kept[0]);
            String::from_utf8_lossy(&v[v.len().saturating_sub(600)..]).lines().rev().find_map(|l| l.strip_prefix("out_time_us=")?.trim().parse::<f64>().ok())
        };
        if let Some(at) = at.map(|a| a / 1e6).filter(|a| *a != done) {
            done = at;
            tell(at);
        }
        std::thread::sleep(Duration::from_millis(if t.elapsed().as_secs() < 1 { 5 } else { 60 }));
    };
    kid.kill();
    let _ = kid.wait();
    for r in readers {
        let _ = r.join();
    }
    let take = |n: usize| std::mem::take(&mut *lock(&kept[n]));
    Ok(Out { ok: ended?, stdout: take(0), stderr: String::from_utf8_lossy(&take(1)).into_owned() })
}

/// Light, good, best.
pub type Quality = u8;
/// The most that a second of video may take, in bits. Sixty more frames a second are not twice the picture.
pub fn rate(w: u32, h: u32, fps: u32, q: Quality) -> u64 {
    let frames = f64::from(fps.min(60)) + f64::from(fps.saturating_sub(60)) * 0.5;
    let bits = [0.065, 0.11, 0.19][usize::from(q.min(2))];
    ((f64::from(w) * f64::from(h) * frames * bits) as u64).max(1_500_000)
}
/// A picture that comes only when it is needed: from one of them on, the video can be cut without encoding again.
pub fn encoder(name: &str, rate: u64, fps: u32, q: Quality) -> Vec<String> {
    let q = usize::from(q.min(2));
    let n = |v: [i32; 3]| v[q].to_string();
    let k = |r: u64| format!("{}k", r / 1000);
    let mut a: Vec<String> = vec!["-c:v".into(), name.into()];
    let mut add = |l: &[&str]| a.extend(l.iter().map(|s| s.to_string()));
    if name.ends_with("_nvenc") {
        add(&["-preset", "p3", "-tune", "hq", "-rc", "vbr", "-cq", &n([31, 27, 22]), "-b:v", "0", "-maxrate", &k(rate), "-bufsize", &k(rate)]);
    } else if name.ends_with("_amf") {
        add(&["-usage", "transcoding", "-quality", "speed", "-rc", "vbr_peak", "-b:v", &k(rate * 7 / 10), "-maxrate", &k(rate), "-bufsize", &k(rate)]);
    } else if name.ends_with("_qsv") {
        add(&["-preset", "veryfast", "-b:v", &k(rate * 7 / 10), "-maxrate", &k(rate), "-bufsize", &k(rate)]);
    } else if name.ends_with("_mf") {
        add(&["-hw_encoding", "1", "-b:v", &k(rate * 8 / 10)]);
    } else {
        // no whole picture out of its time: where the scene changes, libx264 puts one that the pictures after it do not obey, and
        // the file would call it a place to cut
        add(&["-sc_threshold", "0", "-preset", "superfast", "-crf", &n([25, 22, 19]), "-maxrate", &k(rate), "-bufsize", &k(rate)]);
    }
    if name.starts_with("h264_nvenc") || name == "libx264" {
        add(&["-profile:v", "high"]);
    }
    add(&["-bf", "0", "-g", &fps.to_string()]);
    a
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub seconds: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub audio: u32,
}
/// The list of what is inside that `ffmpeg -i` prints.
pub fn parse(text: &str) -> Info {
    let find = |r: &str| regex::Regex::new(r).expect("a fixed pattern").captures(text);
    let mut i = Info::default();
    if let Some(c) = find(r"Duration:\s*(\d+):(\d+):(\d+(?:\.\d+)?)") {
        let n = |k: usize| c[k].parse::<f64>().unwrap_or(0.0);
        i.seconds = n(1) * 3600.0 + n(2) * 60.0 + n(3);
    }
    if let Some(c) = find(r"Video: [^\r\n]*?, (\d{2,5})x(\d{2,5})") {
        (i.width, i.height) = (c[1].parse().unwrap_or(0), c[2].parse().unwrap_or(0));
    }
    i.fps = find(r"Video: [^\r\n]*?, ([\d.]+) fps").and_then(|c| c[1].parse().ok()).unwrap_or(0.0);
    i.audio = text.lines().filter(|l| l.contains(": Audio: ") && l.trim_start().starts_with("Stream #0:")).count() as u32;
    i
}
/// What a file is and a picture of it, at most `side` points wide.
pub fn look(file: &Path, at: f64, side: u32) -> R<(Info, Option<image::RgbaImage>)> {
    let mut c = command()?;
    c.args(["-nostdin", "-threads", "2", "-ss", &format!("{at:.3}"), "-i"]).arg(file);
    c.args(["-an", "-frames:v", "1", "-vf", &format!("scale='min({side},iw)':-2"), "-c:v", "png", "-f", "image2pipe", "-"]);
    let o = run(c, Duration::from_secs(40), &AtomicBool::new(false), |_| {})?;
    let i = parse(&o.stderr);
    if i.width == 0 {
        return Err(last_line(&o.stderr).into());
    }
    Ok((i, image::load_from_memory(&o.stdout).ok().map(|p| p.to_rgba8())))
}

/// The encoders of the graphics card that make a file from pictures in memory, tried once.
pub fn hardware() -> &'static [&'static str] {
    static H: std::sync::OnceLock<Vec<&str>> = std::sync::OnceLock::new();
    H.get_or_init(|| {
        ["h264_nvenc", "h264_amf", "h264_qsv"].into_iter().filter(|e| {
            let go = || -> R<bool> {
                let mut c = command()?;
                c.args(["-loglevel", "error", "-nostdin", "-f", "lavfi", "-i", "color=c=black:s=640x360:r=30", "-frames:v", "5", "-pix_fmt", "nv12"]);
                c.args(encoder(e, 2_000_000, 30, 1)).args(["-f", "null", "-"]);
                Ok(run(c, Duration::from_secs(20), &AtomicBool::new(false), |_| {})?.ok)
            };
            go().unwrap_or(false)
        }).take(1).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_a_file_is() {
        let i = parse("Input #0, mov,mp4, from 'a.mp4':\n  Duration: 00:01:30.50, start: 0.000000, bitrate: 1 kb/s\n  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p(tv, bt470bg/unknown/unknown, progressive), 2560x1440 [SAR 1:1 DAR 16:9], 59.94 fps, 60 tbr\n  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 48000 Hz, stereo\n  Stream #0:2: Audio: aac\n");
        assert_eq!(i, Info { seconds: 90.5, width: 2560, height: 1440, fps: 59.94, audio: 2 });
        assert_eq!(parse("nope"), Info::default());
        assert_eq!(last_line("a\n b: failed\nConversion failed!\n\n"), "b: failed");
    }
    /// A drawing that turns white twice a second: what the file calls whole is once a second and nowhere else.
    #[test]
    fn whole_pictures_come_only_at_their_time() {
        let f = dh_core::settings::data_dir().join("whole.ts");
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        let mut c = command().unwrap();
        c.args(["-loglevel", "error", "-nostdin", "-y", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=4,drawbox=t=fill:c=white:enable='lt(mod(t,0.5),0.1)',format=yuv420p"]).args(encoder("libx264", 2_000_000, 30, 1)).arg(&f);
        let o = run(c, Duration::from_secs(60), &AtomicBool::new(false), |_| {}).unwrap();
        assert!(o.ok, "{}", o.stderr);
        let k = crate::trim::keys(&f);
        assert!(k.len() == 4 && k.windows(2).all(|w| (w[1] - w[0] - 1.0).abs() < 0.01), "{k:?}");
    }
    #[test]
    fn a_sharper_or_larger_video_takes_more() {
        assert!(rate(1920, 1080, 60, 1) > 12_000_000 && rate(1920, 1080, 60, 1) < 15_000_000);
        assert!(rate(1920, 1080, 120, 1) < 2 * rate(1920, 1080, 60, 1));
        assert!(rate(2560, 1440, 60, 0) < rate(2560, 1440, 60, 1) && rate(1280, 720, 30, 0) >= 1_500_000);
    }
}
