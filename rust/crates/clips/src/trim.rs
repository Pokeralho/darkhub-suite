//! What is done with a clip afterwards: cut, made smaller, or made to fit in a chat.
use crate::ff::{self, Info};
use crate::{R, say};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// A chat that takes ten megabytes takes no byte more.
pub const DISCORD: f64 = 10.0 * 1000.0 * 1000.0;

/// Cut without encoding: it begins in a picture that is whole. Half a picture of difference is the same place.
pub fn whole(start: f64, keys: &[f64], fps: f64) -> bool {
    start <= 0.0 || keys.iter().any(|k| (k - start).abs() <= 0.5 / fps.max(1.0))
}
/// The nearest place where it can be cut without encoding, when it is near enough.
pub fn snap(at: f64, keys: &[f64], reach: f64) -> f64 {
    keys.iter().copied().min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs())).filter(|k| (k - at).abs() <= reach).unwrap_or(at)
}

/// kbit/s of picture and of sound, how much of each side stays, and frames per second. `None`: too long for so few bytes.
pub fn budget(i: &Info, seconds: f64, bytes: f64) -> Option<(f64, f64, f64, f64)> {
    let all = bytes * 0.96 * 8.0 / 1000.0 / seconds;
    let ear = match all { _ if i.audio == 0 => 0.0, 700.0.. => 128.0, 350.0.. => 96.0, _ => 64.0 };
    let eye = (all - ear).min(12_000.0);
    if seconds <= 0.0 || eye < 120.0 {
        return None;
    }
    let fps = if i.fps > 31.0 && eye < 3000.0 { 30.0 } else { i.fps.clamp(1.0, 60.0) };
    let side = (eye * 1000.0 / fps / 0.045 / (f64::from(i.width) * f64::from(i.height)).max(1.0)).sqrt();
    Some((eye, ear, side.min(1.0), fps))
}

fn s(l: &[&str]) -> Vec<String> {
    l.iter().map(|s| s.to_string()).collect()
}
/// Where a part begins, for the arguments before the file, and how long it is. Copied, it begins in the whole picture at or before that
/// time, so a hair after; encoded, pictures before that time are left out, so a hair before.
fn part(from: f64, to: f64, copy: bool) -> (Vec<String>, Vec<String>) {
    (if from > 0.0 { s(&["-ss", &format!("{:.4}", (from + if copy { 0.002 } else { -0.002 }).max(0.0))]) } else { vec![] }, s(&["-t", &format!("{:.4}", to - from)]))
}

#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// From, to. `copy`: without encoding.
    Cut { from: f64, to: f64, copy: bool },
    Fit { from: f64, to: f64, bytes: f64 },
    /// The same, with its index at the beginning: what a recording gets when it ends.
    Whole,
    /// To so many lines, on the graphics card when it can.
    Lines(u32),
}
/// The ways of doing it, tried in order.
fn ways(what: &Do, i: &Info, hw: &[&str]) -> R<Vec<(Vec<String>, Vec<String>)>> {
    let fps = (i.fps.round() as u32).clamp(1, 240);
    let sound = s(&["-map", "0:v:0", "-map", "0:a?", "-c:a", "copy"]);
    let picture = |lines: Option<u32>, e: &str| {
        let l = lines.unwrap_or(i.height);
        let w = (u64::from(i.width) * u64::from(l) / u64::from(i.height.max(1))) as u32;
        ff::encoder(e, ff::rate(w, l, fps, 2), fps, 2)
    };
    Ok(match what {
        Do::Cut { from, to, copy } => {
            let (a, len) = part(*from, *to, *copy);
            if *copy {
                return Ok(vec![(a, [sound, len, s(&["-c:v", "copy", "-avoid_negative_ts", "make_zero"])].concat())]);
            }
            hw.iter().copied().chain(["libx264"]).map(|e| {
                // the sound too, or it would begin at one of its own packets and not where the picture does
                (a.clone(), [s(&["-map", "0:v:0", "-map", "0:a?", "-c:a", "aac", "-b:a", "192k"]), len.clone(), picture(None, e), s(&["-pix_fmt", if e == "libx264" { "yuv420p" } else { "nv12" }])].concat())
            }).collect()
        }
        Do::Fit { from, to, bytes } => {
            let (eye, ear, side, fps) = budget(i, to - from, *bytes).ok_or_else(|| say!("Longo demais para caber em 10 MB: escolha um trecho menor.", "Too long to fit in 10 MB: choose a shorter part."))?;
            let (a, len) = part(*from, *to, false);
            let f = format!("fps={fps},scale=trunc(iw*{side:.4}/2)*2:trunc(ih*{side:.4}/2)*2:flags=lanczos,format=yuv420p");
            let k = |v: f64| format!("{v:.0}k");
            // every track into one: a chat plays only the first
            let ears = if i.audio > 1 { s(&["-filter_complex", &format!("[0:a:0][0:a:1]amix=inputs=2:duration=longest:normalize=0[a];[0:v:0]{f}[v]"), "-map", "[v]", "-map", "[a]"]) } else { s(&["-map", "0:v:0", "-map", "0:a?", "-vf", &f]) };
            vec![(a, [ears, len, s(&["-c:v", "libx264", "-preset", "medium", "-b:v", &k(eye), "-maxrate", &k(eye * 1.4), "-bufsize", &k(eye * 2.0), "-c:a", "aac", "-ac", "2", "-b:a", &k(ear.max(32.0))])].concat())]
        }
        Do::Whole => vec![(vec![], s(&["-map", "0", "-c", "copy"]))],
        Do::Lines(l) => {
            let mut v = vec![];
            for e in hw {
                if *e == "h264_nvenc" {
                    v.push((s(&["-hwaccel", "cuda", "-hwaccel_output_format", "cuda"]), [sound.clone(), s(&["-vf", &format!("scale_cuda=-2:{l}")]), picture(Some(*l), e)].concat()));
                }
                v.push((vec![], [sound.clone(), s(&["-vf", &format!("scale=-2:{l}:flags=bicubic,format=nv12")]), picture(Some(*l), e)].concat()));
            }
            v.push((vec![], [sound, s(&["-vf", &format!("scale=-2:{l}:flags=bicubic,format=yuv420p")]), picture(Some(*l), "libx264")].concat()));
            v
        }
    })
}
/// Makes `out`, which is not there yet. `tell`: from 0 to 1.
pub fn make(file: &Path, out: &Path, i: &Info, what: &Do, cancel: &AtomicBool, mut tell: impl FnMut(f64)) -> R<()> {
    let hw = if matches!(what, Do::Cut { copy: true, .. } | Do::Fit { .. } | Do::Whole) { &[][..] } else { ff::hardware() };
    let mut what = what.clone();
    for _ in 0..5 {
        let seconds = match what { Do::Cut { from, to, .. } | Do::Fit { from, to, .. } => to - from, Do::Lines(_) | Do::Whole => i.seconds };
        let (mut words, mut done) = (String::new(), false);
        for (before, after) in ways(&what, i, hw)? {
            let mut c = ff::command()?;
            c.args(["-loglevel", "error", "-nostdin", "-y", "-progress", "pipe:1", "-nostats"]).args(before).arg("-i").arg(file).args(after).args(["-movflags", "+faststart", "-f", "mp4"]).arg(out);
            let o = ff::run(c, Duration::from_secs(6 * 3600), cancel, |at| tell((at / seconds.max(0.01)).clamp(0.0, 0.99)));
            match o {
                Ok(o) if o.ok => done = true,
                Ok(o) => words = o.stderr,
                Err(e) => {
                    let _ = std::fs::remove_file(out);
                    return Err(e);
                }
            }
            if done {
                break;
            }
            let _ = std::fs::remove_file(out);
        }
        if !done {
            return Err(say!("O vídeo não pôde ser feito ({}).", "The video could not be made ({}).", ff::last_line(&words)));
        }
        // the encoder missed: again with less, until it fits
        let Do::Fit { bytes, .. } = &mut what else { return Ok(()) };
        let size = out.metadata()?.len() as f64;
        if size <= DISCORD.min(*bytes) || size <= DISCORD && *bytes < DISCORD {
            return Ok(());
        }
        *bytes *= 0.95 * DISCORD / size;
    }
    let _ = std::fs::remove_file(out);
    Err(say!("Não coube em 10 MB. Escolha um trecho menor.", "It did not fit in 10 MB. Choose a shorter part."))
}

/// Where the whole pictures are, in seconds: the file is read without decoding it.
pub fn keys(file: &Path) -> Vec<f64> {
    let go = || -> R<Vec<f64>> {
        let mut c = ff::command()?;
        c.args(["-loglevel", "error", "-nostdin", "-discard:v", "nokey", "-i"]).arg(file).args(["-map", "0:v:0", "-c", "copy", "-f", "framecrc", "-"]);
        let o = ff::run(c, Duration::from_secs(60), &AtomicBool::new(false), |_| {})?;
        Ok(times(&String::from_utf8_lossy(&o.stdout)))
    };
    go().unwrap_or_default()
}
/// `0, 1500, 1500, 1500, 1234, 0x..., F=0x0`: the last one is there when the picture is not whole.
fn times(text: &str) -> Vec<f64> {
    let base = text.lines().find_map(|l| l.strip_prefix("#tb 0: ")?.trim().split_once('/').and_then(|(a, b)| Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?))).unwrap_or(0.0);
    text.lines().filter(|l| !l.starts_with('#') && !l.contains("F=0x")).filter_map(|l| Some(l.split(',').nth(2)?.trim().parse::<f64>().ok()? * base)).collect()
}
/// `n` pictures of a video side by side, each `w` by `h`.
pub fn strip(file: &Path, seconds: f64, n: u32, w: u32, h: u32) -> R<image::RgbaImage> {
    let mut c = ff::command()?;
    c.args(["-loglevel", "error", "-nostdin"]);
    // all at time zero, or hstack finds no moment that they have in common and gives nothing
    let mut f = String::new();
    for k in 0..n {
        let at = seconds * (f64::from(k) + 0.5) / f64::from(n);
        // the whole picture before that place: there is always one, also near the end
        c.args(["-threads", "1", "-noaccurate_seek", "-ss", &format!("{at:.2}"), "-i"]).arg(file);
        f += &format!("[{k}:v]trim=end_frame=1,setpts=0,scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h},setsar=1[p{k}];");
    }
    f += &(0..n).map(|k| format!("[p{k}]")).collect::<String>();
    c.args(["-filter_complex", &format!("{f}hstack=inputs={n}"), "-frames:v", "1", "-c:v", "png", "-f", "image2pipe", "-"]);
    let o = ff::run(c, Duration::from_secs(60), &AtomicBool::new(false), |_| {})?;
    image::load_from_memory(&o.stdout).map(|i| i.to_rgba8()).map_err(|_| ff::last_line(&o.stderr).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn where_it_can_be_cut() {
        let keys = [0.0, 1.0, 2.0, 3.0];
        assert!(whole(0.0, &[], 60.0) && whole(2.005, &keys, 60.0) && !whole(2.02, &keys, 60.0) && whole(2.015, &keys, 30.0));
        assert_eq!((snap(1.9, &keys, 0.2), snap(1.5, &keys, 0.2), snap(1.5, &[], 0.2)), (2.0, 1.5, 1.5));
        assert_eq!(times("#tb 0: 1/90000\n#media_type 0: video\n0,          0,          0,     1500,    12, 0xab\n0,   1500,  1500, 1500, 12, 0xab, F=0x0\n0, 90000, 90000, 1500, 12, 0xcd, S=1, 8, 0x1\n"), [0.0, 1.0]);
    }
    #[test]
    fn what_fits_in_a_chat() {
        let i = Info { seconds: 60.0, width: 2560, height: 1440, fps: 60.0, audio: 1 };
        let (eye, ear, side, fps) = budget(&i, 10.0, DISCORD).unwrap();
        assert!((7000.0..8000.0).contains(&eye) && ear == 128.0 && side < 1.0 && fps == 60.0, "{eye} {side}");
        let (eye, .., fps) = budget(&i, 60.0, DISCORD).unwrap();
        assert!((1000.0..1300.0).contains(&eye) && fps == 30.0);
        assert!(budget(&i, 1200.0, DISCORD).is_none() && budget(&i, 0.0, DISCORD).is_none());
    }
    #[test]
    fn the_ways() {
        let i = Info { seconds: 60.0, width: 2560, height: 1440, fps: 60.0, audio: 2 };
        let say = |w: &Do, hw: &[&str]| ways(w, &i, hw).unwrap().into_iter().map(|(a, b)| format!("{} | {}", a.join(" "), b.join(" "))).collect::<Vec<_>>();
        let c = say(&Do::Cut { from: 2.0, to: 5.5, copy: true }, &["h264_nvenc"]);
        assert!(c.len() == 1 && c[0].starts_with("-ss 2.0020 | ") && c[0].contains("-t 3.5000") && c[0].contains("-c:v copy") && !c[0].contains("aac"), "{c:?}");
        let c = say(&Do::Cut { from: 0.0, to: 5.5, copy: false }, &["h264_nvenc"]);
        assert!(c.len() == 2 && c[0].starts_with(" | ") && c[0].contains("h264_nvenc") && c[1].contains("libx264"), "{c:?}");
        let c = say(&Do::Lines(1080), &["h264_nvenc"]);
        assert!(c.len() == 3 && c[0].contains("cuda") && c[0].contains("scale_cuda=-2:1080") && c[2].contains("libx264"), "{c:?}");
        let c = say(&Do::Fit { from: 0.0, to: 20.0, bytes: DISCORD }, &[]);
        assert!(c[0].contains("amix=inputs=2") && c[0].contains("fps=60"), "{c:?}");
        assert!(ways(&Do::Fit { from: 0.0, to: 3600.0, bytes: DISCORD }, &i, &[]).is_err());
    }
}
