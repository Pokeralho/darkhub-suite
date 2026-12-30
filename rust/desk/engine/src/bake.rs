//! Videos: the drawing of a theme made once and played for ever, and the ones of the person that Windows cannot play as they are.
//! The ffmpeg that comes with DarkHub writes them, always in H.264: every card and every Windows has it.
use crate::draw::{Gpu, Program};
use crate::video::Video;
use crate::win::Monitor;
use crate::{Fail, Home, R, Theme, bundled};
use desk_model::files::Config;
use desk_model::rules::{self, MARK, Moment};
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use windows::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW};

/// The widest that H.264 goes in the cards.
const WIDEST: u32 = 4096;
/// A film as wallpaper would fill the disk: only its beginning.
const LONGEST: &str = "600";

pub fn cache(home: &Home) -> PathBuf {
    home.dir().join("cache")
}
fn of_theme(home: &Home, key: &str, [w, h]: [u32; 2]) -> PathBuf {
    cache(home).join(format!("video-{key}-{w}x{h}.mp4"))
}
/// Another file with the same name is another video.
pub fn own_key(file: &Path) -> R<String> {
    let m = std::fs::metadata(file).map_err(|e| Fail(format!("{}: {e}", file.display())))?;
    let when = m.modified()?.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    Ok(rules::key([file.to_string_lossy().as_bytes(), &m.len().to_le_bytes(), &when.to_le_bytes()]))
}
/// The video to play for the one that was chosen, once `own` looked at it: itself, or a copy that Windows can play.
fn of_person(home: &Home, file: &Path) -> Option<PathBuf> {
    let base = cache(home).join(format!("own-{}", own_key(file).ok()?));
    Some(base.with_extension("mp4")).filter(|f| f.exists()).or_else(|| base.with_extension("txt").exists().then(|| file.into()))
}
/// One for each monitor, or what is missing: the arguments of `make`.
pub fn files(home: &Home, theme: &Theme, c: &Config, monitors: &[Monitor]) -> Result<Vec<PathBuf>, Vec<String>> {
    if let Some(v) = &c.video {
        return of_person(home, v).map(|f| vec![f; monitors.len()]).ok_or_else(|| vec!["own".into()]);
    }
    let all: Vec<_> = monitors.iter().map(|m| (m.size(), of_theme(home, &theme.key, m.size()))).collect();
    match all.iter().find(|(_, f)| !f.exists()) {
        Some(([w, h], _)) => Err(vec!["video".into(), w.to_string(), h.to_string()]),
        None => Ok(all.into_iter().map(|x| x.1).collect()),
    }
}

/// The encoders of the cards first; the last one works anywhere.
const ENCODERS: [&[&str]; 4] = [
    &["h264_nvenc", "-preset", "p5", "-tune", "hq", "-rc", "vbr", "-cq", "18", "-b:v", "0", "-spatial-aq", "1"],
    &["h264_amf", "-usage", "transcoding", "-quality", "quality", "-rc", "cqp", "-qp_i", "18", "-qp_p", "20"],
    &["h264_qsv", "-preset", "medium", "-global_quality", "18"],
    &["libx264", "-preset", "medium", "-crf", "17"],
];
fn ffmpeg() -> R<Command> {
    let mut c = Command::new(bundled("node_modules/ffmpeg-static/ffmpeg.exe").ok_or("the ffmpeg of DarkHub is missing")?);
    c.creation_flags((CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS).0).args(["-hide_banner", "-loglevel", "error", "-y"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    Ok(c)
}
/// `input` puts what comes before the filters; `feed` gives the pictures, when they come from here.
fn encode(out: &Path, input: impl Fn(&mut Command), mut feed: impl FnMut(&mut dyn Write) -> R<()>) -> R<()> {
    std::fs::create_dir_all(out.parent().ok_or("no folder")?)?;
    let part = out.with_extension("part");
    let mut why = Fail("ffmpeg".into());
    for e in ENCODERS {
        let mut c = ffmpeg()?;
        input(&mut c);
        c.args(["-an", "-sn", "-map_metadata", "-1", "-vf", &format!("scale='trunc(min({WIDEST},iw)/2)*2':-2:out_color_matrix=bt709:out_range=tv,format=yuv420p"), "-c:v"]).args(e);
        // one whole picture each second: the jump to the beginning is quick
        c.args(["-bf", "0", "-g", "60", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv", "-movflags", "+faststart", "-f", "mp4"]).arg(&part);
        let mut kid = c.spawn()?;
        let mut err = kid.stderr.take().ok_or("no pipe")?;
        let said = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = err.by_ref().take(20_000).read_to_string(&mut s);
            let _ = std::io::copy(&mut err, &mut std::io::sink());
            s
        });
        let fed = match kid.stdin.take() {
            Some(mut i) => feed(&mut i),
            None => Ok(()),
        };
        let ok = kid.wait()?.success();
        let said = said.join().unwrap_or_default();
        if ok && fed.is_ok() {
            return Ok(std::fs::rename(&part, out)?);
        }
        let _ = std::fs::remove_file(&part);
        why = Fail(said.lines().map(str::trim).rfind(|l| !l.is_empty()).map_or_else(|| fed.err().map_or("ffmpeg".into(), |e| e.0), String::from));
    }
    Err(why)
}

/// `make video <width> <height>`: writes how far it is, 0..1, a line each.
pub fn theme(home: &Home, size: [u32; 2]) -> R<()> {
    let t = home.themed(&home.config())?;
    bake(&t, size, t.t.wallpaper.live.period, &of_theme(home, &t.key, size))
}
pub fn bake(t: &Theme, size: [u32; 2], seconds: f32, out: &Path) -> R<()> {
    if size.iter().any(|x| !(64..=8192).contains(x)) {
        return Err(format!("not a size: {size:?}").into());
    }
    let g = Gpu::new(false)?;
    let p = Program::wgsl(&g, &t.shader)?;
    let fps = t.t.wallpaper.baked.fps;
    let frames = (seconds * fps as f32).round().max(1.0) as usize;
    let to = g.canvas(size)?;
    let view = g.view(&to)?;
    // the card draws the next ones while an older one is read
    let ring = [g.copy(size)?, g.copy(size)?, g.copy(size)?];
    let input = |c: &mut Command| {
        c.args(["-f", "rawvideo", "-pix_fmt", "bgra", "-s", &format!("{}x{}", size[0], size[1]), "-r", &fps.to_string(), "-i", "-"]).stdin(Stdio::piped());
    };
    encode(out, input, |pipe| {
        for n in 0..frames + ring.len() {
            if n >= ring.len() {
                g.lines(&ring[n % ring.len()], size, |l| pipe.write_all(l))?;
                if n % 16 == 0 {
                    println!("{:.3}", (n - ring.len()) as f32 / frames as f32);
                }
            }
            if n < frames {
                p.draw(&g, &view, size, &rules::uniform(&t.t, size, Moment { time: n as f32 / fps as f32, ..MARK }));
                unsafe { g.c.CopyResource(&ring[n % ring.len()], &to) };
            }
        }
        Ok(())
    })
}

/// `make own`: looks at the video of the person, and makes a copy when Windows cannot play it.
pub fn own(home: &Home) -> R<()> {
    let file = home.config().video.ok_or("no video was chosen")?;
    let base = cache(home).join(format!("own-{}", own_key(&file)?));
    std::fs::create_dir_all(cache(home))?;
    match Video::open(&Gpu::new(true)?, &file, false) {
        Ok(_) => Ok(std::fs::write(base.with_extension("txt"), file.to_string_lossy().as_bytes())?),
        Err(_) => encode(&base.with_extension("mp4"), |c| {
            c.args(["-t", LONGEST, "-i"]).arg(&file);
        }, |_| Ok(())),
    }
}

/// Deletes what no choice of now uses.
pub fn tidy(home: &Home, keep: &[&str]) {
    for f in std::fs::read_dir(cache(home)).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if ["video-", "own-", "still-", "shader-"].iter().any(|p| name.starts_with(p)) && !keep.iter().any(|k| name.contains(k)) {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Bakes a second of Eclipse, plays it back and compares: on no screen, in a folder of its own.
    #[test]
    fn a_drawing_goes_into_a_video_and_comes_back() {
        let d = std::env::temp_dir().join(format!("desk-bake-{}", std::process::id()));
        let home = Home { data: d.clone() };
        let t = home.theme("pokeralho.eclipse").unwrap();
        let (size, f) = ([640, 360], d.join("a.mp4"));
        bake(&t, size, 1.0, &f).unwrap();
        let g = Gpu::new(true).unwrap();
        let mut v = Video::open(&g, &f, true).unwrap();
        assert_eq!(v.size, size);
        let to = g.canvas(size).unwrap();
        let view = g.view(&to).unwrap();
        // the 91st tick is in the second time round: the same as the 31st
        let mut seen = vec![];
        for n in 0..=91 {
            v.show(&g, f64::from(n) / 60.0 + 0.004).unwrap();
            if n == 31 || n == 91 {
                v.draw(&g, &view, size);
                seen.push(g.read(&to, size).unwrap());
            }
        }
        Program::wgsl(&g, &t.shader).unwrap().draw(&g, &view, size, &rules::uniform(&t.t, size, Moment { time: 31.0 / 60.0, ..MARK }));
        let live = g.read(&to, size).unwrap();
        let far = |a: &[u8], b: &[u8]| a.chunks_exact(4).zip(b.chunks_exact(4)).map(|(a, b)| (0..3).map(|k| f64::from(a[k].abs_diff(b[k]))).sum::<f64>()).sum::<f64>() / (a.len() / 4 * 3) as f64;
        println!("video against drawing {:.3}, second time against first {:.3}", far(&seen[0], &live), far(&seen[1], &seen[0]));
        assert!(far(&seen[0], &live) < 1.5 && far(&seen[1], &seen[0]) < 0.6);
        // a GIF is not a video for Windows, so it is made into one
        let gif = d.join("b.gif");
        assert!(ffmpeg().unwrap().args(["-f", "lavfi", "-i", "testsrc=size=321x201:rate=10:duration=1"]).arg(&gif).status().unwrap().success());
        desk_model::files::save(&d.join(desk_model::files::CONFIG), &Config { video: Some(gif.clone()), ..Default::default() }).unwrap();
        assert_eq!(of_person(&home, &gif), None);
        own(&home).unwrap();
        let made = of_person(&home, &gif).unwrap();
        assert_eq!((made.extension().unwrap().to_str(), Video::open(&g, &made, false).unwrap().size), (Some("mp4"), [320, 200]));
        // and a video that Windows plays stays where it is
        desk_model::files::save(&d.join(desk_model::files::CONFIG), &Config { video: Some(f.clone()), ..Default::default() }).unwrap();
        own(&home).unwrap();
        assert_eq!(of_person(&home, &f), Some(f));
        tidy(&home, &["nothing"]);
        assert_eq!(std::fs::read_dir(cache(&home)).unwrap().count(), 0);
        drop(v);
        std::fs::remove_dir_all(d).unwrap();
    }
}
