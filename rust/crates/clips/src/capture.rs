//! ffmpeg that turns a monitor into pieces of one second, each one beginning with a whole picture. The video, or the pictures for it,
//! come from `grab`; where that cannot be, ffmpeg takes them in the old way of Windows.
use crate::ff::{self, Quality};
use crate::grab::Feed;
use crate::{R, Say, lock, ring, say};
use dh_core::proc;
use dh_core::user::Kid;
use std::io::{BufRead, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub key: String,
    pub name: String,
    pub primary: bool,
    /// Left, top, right, bottom.
    pub at: [i32; 4],
    pub hz: u32,
    /// Graphics card and output of it, as DXGI and ffmpeg count them. `None`: only the old way of Windows reaches it.
    pub card: Option<(u32, u32)>,
    pub vendor: u32,
    pub hdr: bool,
    /// On its side: it comes lying down from the desktop duplication.
    pub turned: bool,
}
impl Target {
    pub fn size(&self) -> (u32, u32) {
        ((self.at[2] - self.at[0]).max(2) as u32 & !1, (self.at[3] - self.at[1]).max(2) as u32 & !1)
    }
}
/// The monitors, each with the card that it is connected to.
pub fn targets() -> Vec<Target> {
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED};
    use windows::Win32::Graphics::Dxgi::*;
    use windows::core::Interface;
    let mut l: Vec<(isize, Target)> = dh_core::sys::screens().into_iter().map(|s| (s.id, Target { key: s.key, name: s.name, primary: s.primary, at: s.at, hz: s.hz, card: None, vendor: 0, hdr: false, turned: false })).collect();
    // SAFETY: only questions to DXGI
    unsafe {
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() else { return l.into_iter().map(|t| t.1).collect() };
        for a in 0.. {
            let Ok(card) = f.EnumAdapters1(a) else { break };
            let vendor = card.GetDesc1().map_or(0, |d| d.VendorId);
            for o in 0.. {
                let Ok(out) = card.EnumOutputs(o) else { break };
                let Ok(d) = out.GetDesc() else { continue };
                if let Some((_, t)) = l.iter_mut().find(|t| t.0 == d.Monitor.0 as isize) {
                    t.vendor = vendor;
                    t.card = Some((a, o));
                    t.turned = ![DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED].contains(&d.Rotation);
                    t.hdr = out.cast::<IDXGIOutput6>().and_then(|o| o.GetDesc1()).is_ok_and(|d| d.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020);
                }
            }
        }
    }
    let mut l: Vec<Target> = l.into_iter().map(|t| t.1).collect();
    l.sort_by_key(|t| (t.at[0], t.at[1]));
    l
}
/// The height for a video of 1080 or 720 lines: of a monitor on its side, the lines are the short one. `None`: it is not larger.
pub fn height(w: u32, h: u32, lines: u32) -> Option<u32> {
    let short = w.min(h);
    (lines > 0 && lines < short).then(|| ((u64::from(h) * u64::from(lines) / u64::from(short) + 1) & !1) as u32)
}
/// The chosen one; when it is not there, one with its name, then the main one.
pub fn choose<'a>(all: &'a [Target], key: &str) -> Option<&'a Target> {
    let name = key.rsplit_once('@').map_or(key, |k| k.0);
    all.iter().find(|t| t.key == key).or_else(|| all.iter().find(|t| t.name == name && !key.is_empty())).or_else(|| all.iter().find(|t| t.primary)).or(all.first())
}

/// `on` is being recorded in the place of the chosen one, which came back.
pub fn back(all: &[Target], key: &str, on: &str) -> bool {
    choose(all, key).is_some_and(|t| t.key != on)
}

/// Can programs see the desktop now? Not while Windows asks for permission (UAC) nor with the PC locked.
pub fn desktop_open() -> bool {
    use windows::Win32::System::StationsAndDesktops::*;
    // SAFETY: the handle is closed here
    unsafe {
        OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS).map(|d| _ = CloseDesktop(d)).is_ok()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// By `grab`: the card and its output. `dup`: with the desktop duplication, also where Windows has something better.
    Card { card: u32, out: u32, dup: bool },
    /// The old way, by the processor. It works on any PC.
    Gdi([i32; 4]),
    /// A drawing, made by ffmpeg or by `grab` on a card: everything after it is the same.
    Drawn { card: Option<u32>, seconds: Option<f64>, still: bool },
}
/// H.264 or HEVC, and who makes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Way {
    pub encoder: &'static str,
    /// By `coder`, without leaving the card; if not, ffmpeg makes it from pictures in the memory of the PC.
    pub card: bool,
}
impl Way {
    pub fn hevc(&self) -> bool {
        self.encoder.starts_with("hevc")
    }
    pub fn on_card(&self) -> bool {
        self.encoder != "libx264"
    }
    pub fn label(&self) -> &'static str {
        match self.encoder.rsplit('_').next() {
            Some("nvenc") => "NVENC",
            Some("amf") => "AMD AMF",
            Some("qsv") => "Intel Quick Sync",
            Some("mf") => "Media Foundation",
            _ => "x264",
        }
    }
}
/// The encoder of the card failed in the middle of the work: from there on ffmpeg does it.
pub static CODER_OFF: AtomicBool = AtomicBool::new(false);
/// What to try, the maker of the card that drives the monitor first. H.264 of the cards ends at 4096 pixels.
fn ways(vendor: u32, card: bool, w: u32, h: u32) -> Vec<Way> {
    let big = w.max(h) > 4096;
    let e = |h264, hevc| if big { hevc } else { h264 };
    let mut l = [(0x10DE, e("h264_nvenc", "hevc_nvenc")), (0x1002, e("h264_amf", "hevc_amf")), (0x8086, e("h264_qsv", "hevc_qsv")), (0, e("h264_mf", "hevc_mf")), (0, "libx264")];
    let vendor = if vendor == 0x1022 { 0x1002 } else { vendor };
    l.sort_by_key(|x| vendor == 0 || x.0 != vendor);
    let first = (card && !CODER_OFF.load(Relaxed) && l[0].0 != 0 && l[0].0 == vendor).then(|| Way { encoder: l[0].1, card: true });
    first.into_iter().chain(l.map(|x| Way { encoder: x.1, card: false })).collect()
}

#[cfg(test)]
pub fn software() -> Way {
    Way { encoder: "libx264", card: false }
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub source: Source,
    pub way: Way,
    pub w: u32,
    pub h: u32,
    pub fps: u32,
    /// Height of the video when it is smaller than the screen.
    pub lines: Option<u32>,
    pub quality: Quality,
}
impl Plan {
    /// The size of what comes out.
    pub fn out(&self) -> (u32, u32) {
        match self.lines {
            Some(l) => (((u64::from(self.w) * u64::from(l) / u64::from(self.h) + 1) & !1) as u32, l),
            None => (self.w, self.h),
        }
    }
    pub fn rate(&self) -> u64 {
        let (w, h) = self.out();
        ff::rate(w, h, self.fps, self.quality)
    }
    /// `zero`: when the session began, in microseconds since 1970. The first picture is marked with how long after it was grabbed.
    /// `feed`: the pipe with the pictures of `grab`, and the number of the first one.
    fn args(&self, zero: i64, feed: Option<(&str, u64)>) -> Vec<String> {
        let Self { w, h, fps, .. } = *self;
        let mut a: Vec<String> = vec![];
        let mut add = |l: &[&str]| a.extend(l.iter().map(|s| s.to_string()));
        let (ow, oh) = self.out();
        let scale = format!("scale={ow}:{oh}:flags=bilinear:out_color_matrix=bt709:out_range=tv,format={}", if self.way.encoder == "libx264" { "yuv420p" } else { "nv12" });
        let f = match (&self.source, feed) {
            (_, Some((pipe, first))) if self.way.card => {
                // it is already a video: only its time is missing, and each piece has to say what it is
                add(&["-probesize", "200000", "-analyzeduration", "0", "-framerate", &fps.to_string(), "-f", if self.way.hevc() { "hevc" } else { "h264" }, "-i", pipe, "-map", "0:v", "-c:v", "copy"]);
                add(&["-bsf:v", &format!("setts=pts=N+{first}:dts=N+{first}:duration=1:time_base=1/{fps},dump_extra=freq=keyframe")]);
                return a;
            }
            (_, Some((pipe, first))) => {
                add(&["-probesize", "32", "-f", "rawvideo", "-pixel_format", "nv12", "-video_size", &format!("{ow}x{oh}"), "-framerate", &fps.to_string(), "-i", pipe]);
                format!("[0:v]setpts=PTS+{first}")
            }
            (Source::Drawn { seconds, still, .. }, _) => {
                // white for a tenth of every second, by the time that it will be marked with
                let d = seconds.map(|s| format!(":d={s}")).unwrap_or_default();
                let (from, box_) = if *still { ("smptehdbars", "") } else { ("testsrc2", ",drawbox=t=fill:c=white:enable='lt(mod(t,1),0.1)'") };
                format!("{from}=s={w}x{h}:r={fps}{d},realtime,{}{box_},fps={fps},{scale}", stamp(zero))
            }
            (Source::Gdi([x, y, ..]), _) => {
                // here every picture already comes with the time of the PC when it was taken; the first ones wait while ffmpeg starts
                add(&["-copyts"]);
                add(&["-thread_queue_size", "16", "-f", "gdigrab", "-framerate", &fps.to_string(), "-offset_x", &x.to_string(), "-offset_y", &y.to_string(), "-video_size", &format!("{w}x{h}"), "-i", "desktop"]);
                format!("[0:v]setpts='PTS-{zero}/1000000/TB',fps={fps},{scale}")
            }
            (Source::Card { .. }, None) => unreachable!("only `grab` reaches it"),
        };
        a.extend(["-filter_complex".into(), format!("{f}[v]"), "-map".into(), "[v]".into()]);
        a.extend(ff::encoder(self.way.encoder, self.rate(), fps, self.quality));
        a.extend(["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv", "-fps_mode", "vfr"].map(String::from));
        a
    }
    /// A few pictures through all of it, into nothing.
    fn works(&self) -> bool {
        if let (Source::Card { card, .. }, true) = (&self.source, self.way.card) {
            return crate::grab::works(self, *card);
        }
        let go = || -> R<bool> {
            let p = Self { source: Source::Drawn { card: None, seconds: Some(0.15), still: false }, ..self.clone() };
            let mut c = ff::command()?;
            c.args(["-loglevel", "error", "-nostdin"]).args(p.args(0, None)).args(["-f", "null", "-"]);
            Ok(ff::run(c, Duration::from_secs(20), &AtomicBool::new(false), |_| {})?.ok)
        };
        go().unwrap_or(false)
    }
}
/// The first picture gets its real time and the rest follow it.
fn stamp(zero: i64) -> String {
    format!("setpts='if(eq(N\\,0)\\,st(0\\,RTCTIME-{zero}))*0+PTS-STARTPTS+ld(0)/1000000/TB'")
}

/// Of each monitor and size, the way that worked.
type Known = (Option<(u32, u32)>, u32, u32, u32, u32, u32);
static KNOWN: Mutex<Vec<(Known, Way)>> = Mutex::new(vec![]);

/// The best way failed when `now` was chosen, maybe only because the PC was still starting. True: it works after all, and the next
/// `plan` takes it.
pub fn better(t: &Target, now: Plan) -> std::thread::JoinHandle<bool> {
    let best = ways(t.vendor, t.card.is_some(), now.w, now.h).swap_remove(0);
    std::thread::spawn(move || {
        let ok = best != now.way && Plan { way: best, ..now.clone() }.works();
        if ok {
            lock(&KNOWN).retain(|k| k.1 != now.way);
        }
        ok
    })
}

/// The first way that works for this monitor: tried with a drawing, and remembered while DarkHub is open.
/// `dup` and `gdi`: not in the best way of Windows, and not even in the second one.
pub fn plan(t: &Target, dup: bool, gdi: bool, fps: u32, lines: u32, quality: Quality) -> Plan {
    let ((w, h), card) = (t.size(), t.card.filter(|_| !gdi));
    let source = card.map_or(Source::Gdi(t.at), |(card, out)| Source::Card { card, out, dup: dup && !t.turned });
    let lines = height(w, h, lines);
    let make = |way: Way| Plan { source: source.clone(), way, w, h, fps, lines, quality };
    let key = (card, t.vendor, w, h, lines.unwrap_or(0), fps);
    if let Some(k) = lock(&KNOWN).iter().find(|k| k.0 == key && !(k.1.card && CODER_OFF.load(Relaxed))) {
        return make(k.1.clone());
    }
    let mut all = ways(t.vendor, card.is_some(), w, h);
    let last = all.pop().expect("x264 is always there");
    let way = all.into_iter().find(|w| make(w.clone()).works()).unwrap_or(last);
    let mut l = lock(&KNOWN);
    l.retain(|k| k.0 != key);
    l.push((key, way.clone()));
    drop(l);
    make(way)
}

pub enum Event {
    /// Of which run, file name, start and end in seconds.
    Piece(u32, String, f64, f64),
    /// It ended, asked or not, with its last words.
    Ended(u32, String),
}
/// ffmpeg grabbing. Dropped, it is stopped at once.
pub struct Run {
    pub id: u32,
    pub plan: Plan,
    kid: Arc<Kid>,
    /// Kept open: ffmpeg looks there now and then.
    input: Option<std::fs::File>,
    /// Of `grab`: without more pictures, ffmpeg finishes what it has.
    stop: Option<Arc<AtomicBool>>,
    pictures: Option<Arc<AtomicU32>>,
    asked: bool,
    _group: Option<proc::Group>,
}
impl Run {
    /// Pieces go to `dir`.
    pub fn start(id: u32, plan: Plan, dir: &Path, zero: i64, tell: Sender<Event>) -> R<Self> {
        #[cfg(test)]
        if !matches!(plan.source, Source::Drawn { .. }) && std::env::var_os("DH_SCREEN_YES").is_none() {
            dh_core::sys::only_in_vm(); // a test never sees a real screen, but with the yes of who is in front of it
        }
        let mut c = ff::command()?;
        let feed = matches!(plan.source, Source::Card { .. } | Source::Drawn { card: Some(_), .. }).then(|| Feed::start(&plan, zero)).transpose()?;
        c.current_dir(dir).args(["-loglevel", "error"]).args(plan.args(zero, feed.as_ref().map(|f| (&*f.pipe, f.first))));
        c.args(["-f", "segment", "-segment_time", "1", "-segment_format", "mpegts", "-segment_format_options", "mpegts_flags=+resend_headers+initial_discontinuity", "-segment_list", "pipe:1", "-segment_list_type", "csv", "-segment_list_size", "0", "-muxdelay", "0", "-muxpreload", "0", &format!("r{id}-%06d.ts")]);
        let mut kid = match proc::start(&mut c) {
            Ok(k) => k,
            Err(e) => {
                let _ = feed.map(Feed::end);
                return Err(e.into());
            }
        };
        let _group = proc::Group::new(&kid);
        let (input, out, mut err) = (kid.stdin.take(), kid.stdout.take().expect("piped"), kid.stderr.take().expect("piped"));
        let kid = Arc::new(kid);
        let words = std::thread::spawn(move || {
            let (mut all, mut b) = (vec![], [0; 4096]);
            while let Ok(n @ 1..) = err.read(&mut b) {
                all.extend_from_slice(&b[..n]);
                let old = all.len().saturating_sub(4096);
                all.drain(..old);
            }
            String::from_utf8_lossy(&all).into_owned()
        });
        let (k, stop, pictures) = (kid.clone(), feed.as_ref().map(|f| f.stop.clone()), feed.as_ref().map(|f| f.pictures.clone()));
        std::thread::spawn(move || {
            for l in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                if let Some((name, start, end)) = ring::line(&l) {
                    let _ = tell.send(Event::Piece(id, name, start, end));
                }
            }
            let _ = k.wait();
            // Windows lets a program grab a monitor only once: the next run begins after this one let go. What went wrong there says more
            let grabbed = feed.map_or(Ok(()), Feed::end);
            let words = words.join().unwrap_or_default();
            let _ = tell.send(Event::Ended(id, grabbed.map_or_else(|e| e.1, |()| words)));
        });
        Ok(Self { id, plan, kid, input, stop, pictures, asked: false, _group })
    }
    /// Asks it to finish the last piece.
    pub fn quit(&mut self) {
        if std::mem::replace(&mut self.asked, true) {
            return;
        }
        if let Some(s) = &self.stop {
            s.store(true, Relaxed);
        } else if let Some(i) = &mut self.input {
            let _ = i.write_all(b"q").and_then(|()| i.flush()); // it may have ended by itself
        }
    }
    /// How many different pictures Windows gave. `None`: only `grab` knows.
    pub fn pictures(&self) -> Option<u32> {
        self.pictures.as_ref().map(|n| n.load(Relaxed))
    }
    pub fn kill(&self) {
        self.kid.kill();
    }
}
impl Drop for Run {
    fn drop(&mut self) {
        self.kid.kill();
    }
}

/// Why a capture could not go on, in plain words, and what ffmpeg said.
pub fn why(words: &str) -> Say {
    let l = ff::last_line(words);
    if words.contains("No space left") {
        return say!("O disco encheu.", "The disk is full.");
    }
    say!("O Windows não deixou gravar a tela ({}).", "Windows did not let the screen be recorded ({}).", l)
}

#[cfg(test)]
mod tests {
    /// All of the work but the grabbing, for the time of a cup of water: who runs it looks at the processor and the memory.
    #[test]
    #[ignore = "measures"]
    fn the_work_of_the_card() {
        let Some(t) = targets().into_iter().find(|t| t.primary && t.card.is_some()) else { return };
        let mut p = plan(&t, false, false, 60, 0, 1);
        p.source = Source::Drawn { card: Some(t.card.unwrap().0), seconds: None, still: true };
        let dir = std::env::temp_dir().join(format!("darkhub-work-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, _rx) = std::sync::mpsc::channel();
        let zero = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros() as i64;
        println!("{:?} {:?}", p.way, p.out());
        let mut r = Run::start(1, p, &dir, zero, tx).unwrap();
        std::thread::sleep(Duration::from_secs(14));
        r.quit();
        std::thread::sleep(Duration::from_secs(1));
        drop(r);
        let _ = std::fs::remove_dir_all(dir);
    }
    use super::*;
    fn target(name: &str, at: [i32; 4], primary: bool) -> Target {
        Target { key: format!("{name}@{},{}", at[0], at[1]), name: name.into(), primary, at, hz: 60, card: Some((0, 0)), vendor: 0x10DE, hdr: false, turned: false }
    }
    #[test]
    fn the_monitor_that_was_chosen() {
        let all = [target("A", [-1920, 0, 0, 1080], false), target("B", [0, 0, 2560, 1440], true)];
        let c = |k| &choose(&all, k).unwrap().name;
        assert_eq!((c("A@-1920,0"), c("A@5,5"), c("gone@0,0"), c("")), (&all[0].name, &all[0].name, &all[1].name, &all[1].name));
        assert!(choose(&[], "").is_none());
        // the chosen one was turned off and the main one took its place, until it is there again
        assert!(back(&all, "A@-1920,0", "B@0,0") && !back(&all[1..], "A@-1920,0", "B@0,0") && !back(&all, "A@5,5", "A@-1920,0"));
        assert_eq!(target("C", [0, 0, 1367, 769], true).size(), (1366, 768));
        assert_eq!((height(2560, 1440, 1080), height(1080, 1920, 720), height(1080, 1920, 1080), height(1920, 1080, 0)), (Some(1080), Some(1280), None, None));
    }
    #[test]
    fn the_card_of_the_monitor_first() {
        let e = |v, w| ways(v, false, w, 1440).iter().map(|w| w.encoder).collect::<Vec<_>>();
        assert_eq!(e(0x10DE, 2560), ["h264_nvenc", "h264_amf", "h264_qsv", "h264_mf", "libx264"]);
        assert_eq!(e(0x1002, 2560)[..2], ["h264_amf", "h264_nvenc"]);
        assert_eq!(e(0x8086, 5120)[0], "hevc_qsv", "too wide for H.264");
        assert_eq!(e(0x1414, 1024), e(0x10DE, 1024), "a virtual machine tries them all");
        let c = |v| ways(v, true, 2560, 1440).iter().map(|w| (w.encoder, w.card)).take(2).collect::<Vec<_>>();
        assert_eq!((c(0x1022), c(0x8086)), (vec![("h264_amf", true), ("h264_amf", false)], vec![("h264_qsv", true), ("h264_qsv", false)]));
        assert!(ways(0x1414, true, 1024, 768).iter().all(|w| !w.card));
    }
    #[test]
    fn what_ffmpeg_is_told() {
        let mut p = Plan { source: Source::Card { card: 1, out: 2, dup: false }, way: Way { encoder: "h264_nvenc", card: false }, w: 2560, h: 1440, fps: 60, lines: Some(1080), quality: 1 };
        let a = p.args(77, Some(("the pipe", 9))).join(" ");
        assert!(a.contains("-f rawvideo -pixel_format nv12 -video_size 1920x1080 -framerate 60 -i the pipe -filter_complex [0:v]setpts=PTS+9[v]") && !a.contains("scale=") && a.contains("-g 60") && a.contains("-bf 0"), "{a}");
        p.way.card = true;
        let a = p.args(77, Some(("the pipe", 9))).join(" ");
        assert!(a.contains("-framerate 60 -f h264 -i the pipe") && a.contains("-c:v copy") && a.contains("pts=N+9") && !a.contains("nvenc"), "{a}");
        p = Plan { source: Source::Gdi([-1920, 40, 0, 1120]), way: software(), w: 1920, h: 1080, lines: Some(720), ..p };
        let a = p.args(0, None).join(" ");
        assert!(a.contains("-copyts") && a.contains("-f gdigrab -framerate 60 -offset_x -1920 -offset_y 40 -video_size 1920x1080 -i desktop") && a.contains("scale=1280:720") && a.contains("yuv420p"), "{a}");
        assert_eq!((p.out(), Plan { w: 1366, h: 768, lines: Some(720), ..p.clone() }.out()), ((1280, 720), (1280, 720)));
        assert!(why("x\nav_interleaved_write_frame(): No space left on device\n").1.contains("full"));
    }
    /// Real encoders with a drawing: which ways work here, and the monitors found. Nothing of the screen is read.
    #[test]
    fn the_ways_of_this_pc() {
        let all = targets();
        assert!(all.iter().filter(|t| t.primary).count() <= 1);
        let _ = desktop_open();
        for t in &all {
            let p = plan(t, false, false, 60, 1080, 1);
            println!("{} {:?} {:?} hdr {} -> {:?} {:?} {:?} {} Mb/s", t.name, t.size(), t.card, t.hdr, p.source, p.way, p.lines, p.rate() / 1_000_000);
            assert!(p.works() && t.card.is_some() == matches!(p.source, Source::Card { .. }));
            assert!(matches!(plan(t, false, true, 60, 0, 1).source, Source::Gdi(_)));
            // chosen while the PC was starting, and looked at again when it had started
            assert!(!better(t, p.clone()).join().unwrap() || p.way != ways(t.vendor, t.card.is_some(), p.w, p.h)[0]);
            if t.card.is_some() && p.way.card {
                lock(&KNOWN).iter_mut().filter(|k| k.0.0 == t.card && k.1 == p.way).for_each(|k| k.1 = software());
                let bad = plan(t, false, false, 60, 1080, 1);
                assert_eq!(bad.way, software());
                assert!(better(t, bad).join().unwrap());
                assert_eq!(plan(t, false, false, 60, 1080, 1).way, p.way);
            }
        }
    }
}
