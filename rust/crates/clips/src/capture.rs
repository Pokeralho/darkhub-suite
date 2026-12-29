//! ffmpeg that grabs a monitor and leaves pieces of one second, each one beginning with a whole picture. With the graphics card that
//! drives the monitor, the picture never leaves its memory: Windows' desktop duplication hands it over and the card encodes it.
use crate::ff::{self, Quality};
use crate::{R, Say, lock, ring, say};
use dh_core::proc;
use dh_core::user::Kid;
use std::io::{BufRead, Read, Write};
use std::path::Path;
use std::sync::atomic::AtomicBool;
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
    let mut l: Vec<(isize, Target)> = dh_core::sys::screens().into_iter().map(|s| (s.id, Target { key: s.key, name: s.name, primary: s.primary, at: s.at, hz: s.hz, card: None, vendor: 0, hdr: false })).collect();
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
                    // a monitor on its side comes lying down from the duplication
                    t.card = [DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED].contains(&d.Rotation).then_some((a, o));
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
    /// Desktop duplication: card and output.
    Dda(u32, u32),
    /// The old way, by the processor. It works on any PC.
    Gdi([i32; 4]),
    /// A drawing made by ffmpeg, in the memory of the card or not: everything after it is the same.
    Drawn { card: Option<u32>, seconds: Option<f64>, still: bool },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    /// The picture stays on the card.
    Card,
    /// The same with Intel, whose encoder wants it in its own words.
    Intel,
    /// Through the memory of the PC.
    Memory,
}
/// An encoder and how the picture gets to it.
#[derive(Clone, Debug, PartialEq)]
pub struct Way {
    pub encoder: &'static str,
    route: Route,
}
impl Way {
    pub fn light(&self) -> bool {
        self.route != Route::Memory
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
/// What to try for a card, the lightest first. H.264 of the cards ends at 4096 pixels.
fn ways(vendor: u32, card: bool, w: u32, h: u32) -> Vec<Way> {
    let big = w.max(h) > 4096;
    let e = |h264, hevc| if big { hevc } else { h264 };
    let (nv, amd, intel) = (e("h264_nvenc", "hevc_nvenc"), e("h264_amf", "hevc_amf"), e("h264_qsv", "hevc_qsv"));
    let first = match vendor {
        _ if !card => None,
        0x10DE => Some(Way { encoder: nv, route: Route::Card }),
        0x1002 | 0x1022 => Some(Way { encoder: amd, route: Route::Card }),
        0x8086 => Some(Way { encoder: intel, route: Route::Intel }),
        _ => None,
    };
    let memory = [nv, amd, intel, e("h264_mf", "hevc_mf"), "libx264"].map(|encoder| Way { encoder, route: Route::Memory });
    first.into_iter().chain(memory).collect()
}

#[cfg(test)]
pub fn software() -> Way {
    Way { encoder: "libx264", route: Route::Memory }
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub source: Source,
    pub way: Way,
    pub w: u32,
    pub h: u32,
    pub fps: u32,
    /// Height of the video when it is made smaller here; without a cost only where the card does it.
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
    fn args(&self, zero: i64) -> Vec<String> {
        let Self { w, h, fps, .. } = *self;
        let mut a: Vec<String> = vec![];
        let mut add = |l: &[&str]| a.extend(l.iter().map(|s| s.to_string()));
        let card = match self.source { Source::Dda(c, _) => Some(c), Source::Drawn { card, .. } => card, Source::Gdi(_) => None };
        if let Some(c) = card {
            add(&["-init_hw_device", &format!("d3d11va=dx:{c}"), "-filter_hw_device", "dx"]);
        }
        let from = match &self.source {
            Source::Dda(_, o) => format!("ddagrab=output_idx={o}:framerate={fps}"),
            Source::Gdi([x, y, ..]) => {
                // here every picture already comes with the time of the PC when it was taken; the first ones wait while ffmpeg starts
                add(&["-copyts"]);
                add(&["-thread_queue_size", "16", "-f", "gdigrab", "-framerate", &fps.to_string(), "-offset_x", &x.to_string(), "-offset_y", &y.to_string(), "-video_size", &format!("{w}x{h}"), "-i", "desktop"]);
                "[0:v]null".into()
            }
            Source::Drawn { card, seconds, still } => {
                // white for a tenth of every second, by the time that it will be marked with
                let d = seconds.map(|s| format!(":d={s}")).unwrap_or_default();
                let (from, box_) = if *still { ("smptehdbars", "") } else { ("testsrc2", ",drawbox=t=fill:c=white:enable='lt(mod(t,1),0.1)'") };
                format!("{from}=s={w}x{h}:r={fps}{d},realtime,{}{box_}{}", stamp(zero), if card.is_some() { ",format=bgra,hwupload" } else { "" })
            }
        };
        let mut f = vec![from];
        match self.source {
            Source::Dda(..) => f.push(stamp(zero)),
            Source::Gdi(_) => f.push(format!("setpts='PTS-{zero}/1000000/TB'")),
            Source::Drawn { .. } => {}
        }
        f.push(format!("fps={fps}"));
        let (ow, oh) = self.out();
        match self.way.route {
            Route::Card => {}
            Route::Intel => f.push(format!("hwmap=derive_device=qsv,format=qsv,vpp_qsv=w={ow}:h={oh}:format=nv12")),
            Route::Memory => {
                if card.is_some() {
                    f.push("hwdownload,format=bgra".into());
                }
                f.push(format!("scale={ow}:{oh}:flags=bilinear:out_color_matrix=bt709:out_range=tv,format={}", if self.way.encoder == "libx264" { "yuv420p" } else { "nv12" }));
            }
        }
        a.extend(["-filter_complex".into(), format!("{}[v]", f.join(",")), "-map".into(), "[v]".into()]);
        a.extend(ff::encoder(self.way.encoder, self.rate(), fps, self.quality));
        if self.way.route == Route::Memory {
            a.extend(["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv"].map(String::from));
        }
        a.extend(["-fps_mode", "vfr"].map(String::from));
        a
    }
    /// A few pictures through all of it, into nothing.
    fn works(&self) -> bool {
        let go = || -> R<bool> {
            let card = match self.source { Source::Dda(c, _) => Some(c), _ => None };
            let p = Self { source: Source::Drawn { card, seconds: Some(0.15), still: false }, ..self.clone() };
            let mut c = ff::command()?;
            c.args(["-loglevel", "error", "-nostdin"]).args(p.args(0)).args(["-f", "null", "-"]);
            Ok(ff::run(c, Duration::from_secs(20), &AtomicBool::new(false), |_| {})?.ok)
        };
        go().unwrap_or(false)
    }
}
/// The first picture gets its real time and the rest follow it.
fn stamp(zero: i64) -> String {
    format!("setpts='if(eq(N\\,0)\\,st(0\\,RTCTIME-{zero}))*0+PTS-STARTPTS+ld(0)/1000000/TB'")
}

/// The lightest way that works for this monitor: tried with a drawing, and remembered while DarkHub is open.
pub fn plan(t: &Target, gdi: bool, fps: u32, lines: u32, quality: Quality) -> Plan {
    type Known = (Option<(u32, u32)>, u32, u32, u32);
    static KNOWN: Mutex<Vec<(Known, Way)>> = Mutex::new(vec![]);
    let ((w, h), card) = (t.size(), t.card.filter(|_| !gdi));
    let source = card.map_or(Source::Gdi(t.at), |(c, o)| Source::Dda(c, o));
    let small = height(w, h, lines);
    let make = |way: Way| {
        // on the card, the video is made smaller afterwards: ffmpeg could only do it by bringing every picture to the memory of the PC
        let lines = small.filter(|_| way.route != Route::Card);
        Plan { source: source.clone(), way, w, h, fps, lines, quality }
    };
    let key = (card, t.vendor, w, h);
    if let Some(k) = lock(&KNOWN).iter().find(|k| k.0 == key) {
        return make(k.1.clone());
    }
    let mut all = ways(t.vendor, card.is_some(), w, h);
    let last = all.pop().expect("x264 is always there");
    let way = all.into_iter().find(|w| make(w.clone()).works()).unwrap_or(last);
    lock(&KNOWN).push((key, way.clone()));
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
    asked: bool,
    _group: Option<proc::Group>,
}
impl Run {
    /// Pieces go to `dir`.
    pub fn start(id: u32, plan: Plan, dir: &Path, zero: i64, tell: Sender<Event>) -> R<Self> {
        #[cfg(test)]
        if !matches!(plan.source, Source::Drawn { .. }) {
            dh_core::sys::only_in_vm(); // a test never sees a real screen
        }
        let mut c = ff::command()?;
        c.current_dir(dir).args(["-loglevel", "error"]).args(plan.args(zero));
        c.args(["-f", "segment", "-segment_time", "1", "-segment_format", "mpegts", "-segment_format_options", "mpegts_flags=+resend_headers+initial_discontinuity", "-segment_list", "pipe:1", "-segment_list_type", "csv", "-segment_list_size", "0", "-muxdelay", "0", "-muxpreload", "0", &format!("r{id}-%06d.ts")]);
        let mut kid = proc::start(&mut c)?;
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
        let k = kid.clone();
        std::thread::spawn(move || {
            for l in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                if let Some((name, start, end)) = ring::line(&l) {
                    let _ = tell.send(Event::Piece(id, name, start, end));
                }
            }
            let _ = k.wait();
            let _ = tell.send(Event::Ended(id, words.join().unwrap_or_default()));
        });
        Ok(Self { id, plan, kid, input, asked: false, _group })
    }
    /// Asks it to finish the last piece.
    pub fn quit(&mut self) {
        if !std::mem::replace(&mut self.asked, true) && let Some(i) = &mut self.input {
            let _ = i.write_all(b"q").and_then(|()| i.flush()); // it may have ended by itself
        }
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
    use super::*;
    fn target(name: &str, at: [i32; 4], primary: bool) -> Target {
        Target { key: format!("{name}@{},{}", at[0], at[1]), name: name.into(), primary, at, hz: 60, card: Some((0, 0)), vendor: 0x10DE, hdr: false }
    }
    #[test]
    fn the_monitor_that_was_chosen() {
        let all = [target("A", [-1920, 0, 0, 1080], false), target("B", [0, 0, 2560, 1440], true)];
        let c = |k| &choose(&all, k).unwrap().name;
        assert_eq!((c("A@-1920,0"), c("A@5,5"), c("gone@0,0"), c("")), (&all[0].name, &all[0].name, &all[1].name, &all[1].name));
        assert!(choose(&[], "").is_none());
        assert_eq!(target("C", [0, 0, 1367, 769], true).size(), (1366, 768));
        assert_eq!((height(2560, 1440, 1080), height(1080, 1920, 720), height(1080, 1920, 1080), height(1920, 1080, 0)), (Some(1080), Some(1280), None, None));
    }
    #[test]
    fn the_lightest_way_first() {
        let e = |v, card, w| ways(v, card, w, 1440).iter().map(|w| (w.encoder, w.light())).collect::<Vec<_>>();
        assert_eq!(e(0x10DE, true, 2560)[..2], [("h264_nvenc", true), ("h264_nvenc", false)]);
        assert_eq!(e(0x1002, true, 2560)[0], ("h264_amf", true));
        assert_eq!(e(0x8086, true, 5120)[0], ("hevc_qsv", true), "too wide for H.264");
        assert!(e(0x10DE, false, 2560).iter().all(|w| !w.1), "the old way of Windows is always through memory");
        assert_eq!(e(0x1414, true, 1024).last(), Some(&("libx264", false)));
    }
    #[test]
    fn what_ffmpeg_is_told() {
        let mut p = Plan { source: Source::Dda(1, 2), way: Way { encoder: "h264_nvenc", route: Route::Card }, w: 2560, h: 1440, fps: 60, lines: None, quality: 1 };
        let a = p.args(77).join(" ");
        assert!(a.starts_with("-init_hw_device d3d11va=dx:1 -filter_hw_device dx -filter_complex ddagrab=output_idx=2:framerate=60,setpts="), "{a}");
        assert!(a.contains("RTCTIME-77") && !a.contains("hwdownload") && !a.contains("scale=") && a.contains("-g 60") && a.contains("-bf 0"), "{a}");
        p.way = Way { encoder: "h264_qsv", route: Route::Intel };
        p.lines = Some(1080);
        assert!(p.args(0).join(" ").contains("hwmap=derive_device=qsv,format=qsv,vpp_qsv=w=1920:h=1080:format=nv12"));
        p = Plan { source: Source::Gdi([-1920, 40, 0, 1120]), way: Way { encoder: "libx264", route: Route::Memory }, w: 1920, h: 1080, lines: Some(720), ..p };
        let a = p.args(0).join(" ");
        assert!(a.contains("-copyts") && a.contains("-f gdigrab -framerate 60 -offset_x -1920 -offset_y 40 -video_size 1920x1080 -i desktop") && a.contains("scale=1280:720") && a.contains("yuv420p") && !a.contains("d3d11va"), "{a}");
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
            let p = plan(t, false, 60, 1080, 1);
            println!("{} {:?} {:?} hdr {} -> {:?} {} light {} {:?} {} Mb/s", t.name, t.size(), t.card, t.hdr, p.source, p.way.encoder, p.way.light(), p.lines, p.rate() / 1_000_000);
            assert!(p.works() && t.card.is_some() == matches!(p.source, Source::Dda(..)));
            assert!(matches!(plan(t, true, 60, 0, 1).source, Source::Gdi(_)));
        }
    }
}
