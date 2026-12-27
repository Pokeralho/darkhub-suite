//! The sound of the PC and the microphone on the same clock as the picture. Windows gives no packets while nothing plays, the
//! device may change in the middle and its clock is never exactly ours, so every sample has a place in time and what is missing
//! is silence.
use crate::lock;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

pub const RATE: i64 = 48_000;
/// Further than this from its place is not a clock that runs a little faster: it is a pause, or a device that changed.
const JUMP: i64 = RATE / 50;
/// Two milliseconds from its place: one sample more or less in this packet, which nobody hears.
const DRIFT: i64 = RATE / 500;
/// Packets come at most this late. Silence is only written behind it.
const LATE: i64 = RATE / 10;

/// Seconds since the session began, by the clock with which Windows marks packets of sound.
#[derive(Clone, Copy)]
pub struct Clock(i64);
/// In units of 100 ns, as in the packets.
fn ticks() -> i64 {
    let (mut n, mut f) = (0, 0);
    // SAFETY: two numbers of ours; it cannot fail since Windows XP
    unsafe {
        let _ = QueryPerformanceCounter(&mut n);
        let _ = QueryPerformanceFrequency(&mut f);
    }
    (i128::from(n) * 10_000_000 / i128::from(f.max(1))) as i64
}
impl Clock {
    pub fn start() -> Self {
        Self(ticks())
    }
    pub fn now(&self) -> f64 {
        (ticks() - self.0) as f64 / 1e7
    }
    fn sample(&self, ticks: i64) -> i64 {
        ((i128::from(ticks) - i128::from(self.0)) * i128::from(RATE) / 10_000_000) as i64
    }
    /// The moment zero as the clock of the PC says it, in microseconds since 1970. Asked at every start of ffmpeg: that clock is
    /// corrected by the internet, and this one is not.
    pub fn zero(&self) -> i64 {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros() as i64);
        now - (ticks() - self.0) / 10
    }
}

pub type Frame = [i16; 2];
/// Sample `n` was heard `n / RATE` seconds after the session began.
pub struct Track {
    first: i64,
    data: VecDeque<Frame>,
    /// Samples kept.
    keep: i64,
}
impl Track {
    pub fn new(seconds: f64) -> Self {
        Self { first: 0, data: VecDeque::new(), keep: (seconds * RATE as f64) as i64 }
    }
    pub fn keep(&mut self, seconds: f64) {
        self.keep = (seconds * RATE as f64) as i64;
    }
    pub fn end(&self) -> i64 {
        self.first + self.data.len() as i64
    }
    pub fn silence_to(&mut self, to: i64) {
        if to - self.end() > self.keep {
            // the PC slept: hours of silence that nobody will ask for
            self.data.clear();
            self.first = to - self.keep;
        }
        let n = (to - self.end()).max(0) as usize;
        self.data.extend(std::iter::repeat_n([0; 2], n));
        self.trim();
    }
    fn trim(&mut self) {
        let old = (self.data.len() as i64 - self.keep).max(0);
        self.data.drain(..old as usize);
        self.first += old;
    }
    /// A packet whose first sample was heard at `at`.
    pub fn put(&mut self, at: i64, mut p: &[Frame]) {
        if p.is_empty() {
            return;
        }
        if at - self.end() > JUMP {
            self.silence_to(at);
        }
        let off = at - self.end();
        if off < -JUMP {
            // its beginning is already there as silence
            p = &p[(-off as usize).min(p.len())..];
        } else if off < -DRIFT {
            p = &p[1..];
        } else if off > DRIFT {
            self.data.push_back(p[0]);
        }
        self.data.extend(p);
        self.trim();
    }
    pub fn take(&self, from: i64, to: i64) -> Vec<Frame> {
        (from..to).map(|n| usize::try_from(n - self.first).ok().and_then(|i| self.data.get(i)).copied().unwrap_or_default()).collect()
    }
}
/// The microphone over the sound of the PC.
pub fn mix(a: &mut [Frame], b: &[Frame]) {
    for (a, b) in a.iter_mut().zip(b) {
        *a = [a[0].saturating_add(b[0]), a[1].saturating_add(b[1])];
    }
}
pub fn bytes(f: &[Frame]) -> Vec<u8> {
    f.iter().flatten().flat_map(|s| s.to_le_bytes()).collect()
}

/// How a device writes its sound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub rate: u32,
    pub channels: usize,
    pub bits: u16,
    pub float: bool,
}
impl Shape {
    fn read(self, b: &[u8]) -> f32 {
        match (self.bits, self.float) {
            (32, true) => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            (16, _) => f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0,
            (24, _) => (i32::from_le_bytes([0, b[0], b[1], b[2]]) as f32) / 2_147_483_648.0,
            (32, false) => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0,
            _ => 0.0,
        }
    }
    /// Any number of channels as two: the centre in both, what is behind on its own side, and without the one of the subwoofer.
    fn stereo(self, b: &[u8]) -> Vec<[f32; 2]> {
        let size = usize::from(self.bits / 8);
        b.chunks_exact((size * self.channels).max(1)).map(|f| {
            let s = |n: usize| self.read(&f[n * size..]);
            match self.channels {
                1 => [s(0); 2],
                2 => [s(0), s(1)],
                n => {
                    let mut o = [s(0), s(1)];
                    let centre = matches!(n, 3 | 5..);
                    if centre {
                        o = o.map(|x| x + 0.707 * s(2));
                    }
                    let back = match n { 3 => 3, 4 => 2, 5 => 3, _ => 4 };
                    for c in back..n {
                        o[(c - back) & 1] += 0.707 * s(c);
                    }
                    o
                }
            }
        }).collect()
    }
}
/// From the rate of the device to ours, through four neighbours; packets go on where the last one stopped.
pub struct Rate {
    step: f64,
    at: f64,
    left: Vec<[f32; 2]>,
}
impl Rate {
    pub fn new(from: u32) -> Self {
        Self { step: f64::from(from.max(1)) / RATE as f64, at: 1.0, left: vec![[0.0; 2]] }
    }
    // shortcut: without a filter, what a 96 kHz device plays over 24 kHz, which nobody hears, folds back; add one if it is ever heard
    pub fn turn(&mut self, new: &[[f32; 2]]) -> Vec<Frame> {
        let out = |s: [f32; 2]| s.map(|x| (x * 32767.0).round().clamp(-32768.0, 32767.0) as i16);
        if self.step == 1.0 {
            return new.iter().map(|s| out(*s)).collect();
        }
        self.left.extend(new);
        let mut o = vec![];
        while self.at as usize + 2 < self.left.len() {
            let (i, x) = (self.at as usize, self.at.fract() as f32);
            o.push(out(std::array::from_fn(|c| {
                let [a, b, d, e] = [0, 1, 2, 3].map(|k| self.left[i + k - 1][c]);
                b + 0.5 * x * (d - a + x * (2.0 * a - 5.0 * b + 4.0 * d - e + x * (3.0 * (b - d) + e - a)))
            })));
            self.at += self.step;
        }
        let gone = (self.at as usize - 1).min(self.left.len());
        self.left.drain(..gone);
        self.at -= gone as f64;
        o
    }
}

/// What happens with a source of sound, for the page.
pub const OFF: u8 = 0;
pub const HEARD: u8 = 1;
pub const NO_DEVICE: u8 = 2;
/// Windows does not let programs use the microphone.
pub const REFUSED: u8 = 3;

/// Listens until `stop`: what the PC plays, or the microphone. It never gives up: without a device it writes silence and looks again.
pub fn listen(mic: bool, clock: Clock, track: Arc<Mutex<Track>>, state: Arc<AtomicU8>, stop: Arc<AtomicBool>) {
    #[cfg(test)]
    dh_core::sys::only_in_vm(); // a test never hears a real device
    std::thread::spawn(move || {
        dh_core::sys::keep_com();
        // SAFETY: the pair of COM is kept open by `keep_com`
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        while !stop.load(Relaxed) {
            if let Err(e) = unsafe { hear(mic, clock, &track, &state, &stop) } {
                state.store(if e.code().0 as u32 == 0x8007_0005 { REFUSED } else { NO_DEVICE }, Relaxed);
            }
            // a device that left, or another that took its place
            for _ in 0..if state.load(Relaxed) >= NO_DEVICE { 50 } else { 1 } {
                if stop.load(Relaxed) {
                    break;
                }
                lock(&track).silence_to(clock.sample(ticks()) - LATE);
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    });
}
/// One device, until it goes away (an error) or Windows prefers another.
/// # Safety
/// COM is on in this thread.
unsafe fn hear(mic: bool, clock: Clock, track: &Mutex<Track>, state: &AtomicU8, stop: &AtomicBool) -> windows::core::Result<()> {
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let now = || all.GetDefaultAudioEndpoint(if mic { eCapture } else { eRender }, eConsole);
        let name = |d: &IMMDevice| -> windows::core::Result<Vec<u16>> {
            let p = d.GetId()?;
            let v = p.as_wide().to_vec();
            CoTaskMemFree(Some(p.0.cast()));
            Ok(v)
        };
        let device = now()?;
        let id = name(&device)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let f = client.GetMixFormat()?;
        let shape = shape_of(f);
        let r = client.Initialize(AUDCLNT_SHAREMODE_SHARED, if mic { 0 } else { AUDCLNT_STREAMFLAGS_LOOPBACK }, 2_000_000, 0, f, None);
        CoTaskMemFree(Some(f.cast()));
        r?;
        let from: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        state.store(HEARD, Relaxed);
        let (mut rate, mut turn) = (Rate::new(shape.rate), 0u32);
        let size = shape.channels * usize::from(shape.bits / 8);
        while !stop.load(Relaxed) {
            while from.GetNextPacketSize()? > 0 {
                let (mut p, mut n, mut flags, mut at) = (std::ptr::null_mut(), 0, 0, 0u64);
                from.GetBuffer(&mut p, &mut n, &mut flags, None, Some(&mut at))?;
                let quiet = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || p.is_null();
                let sound = if quiet { vec![[0.0; 2]; n as usize] } else { shape.stereo(std::slice::from_raw_parts(p, n as usize * size)) };
                from.ReleaseBuffer(n)?;
                let mut t = lock(track);
                // without a time that can be trusted it goes after the last one
                let at = if flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0 || at == 0 { t.end() } else { clock.sample(at as i64) };
                t.put(at, &rate.turn(&sound));
            }
            lock(track).silence_to(clock.sample(ticks()) - LATE);
            turn += 1;
            if turn.is_multiple_of(100) && name(&now()?)? != id {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = client.Stop();
        Ok(())
    }
}
/// # Safety
/// `f` comes from Windows and is whole.
unsafe fn shape_of(f: *const WAVEFORMATEX) -> Shape {
    unsafe {
        let w = f.read_unaligned();
        let (tag, bits) = (w.wFormatTag, w.wBitsPerSample);
        // WAVE_FORMAT_EXTENSIBLE says it in the first number of its GUID
        let kind = if tag == 0xFFFE && w.cbSize >= 22 { (*f.cast::<WAVEFORMATEXTENSIBLE>()).SubFormat.data1 as u16 } else { tag };
        Shape { rate: w.nSamplesPerSec, channels: usize::from(w.nChannels.max(1)), bits, float: kind == 3 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ONE: Frame = [1000, -1000];
    fn loud(t: &Track, from: i64, to: i64) -> usize {
        t.take(from, to).iter().filter(|f| f[0] != 0).count()
    }
    #[test]
    fn silence_fills_what_nobody_played() {
        let mut t = Track::new(60.0);
        // nothing for a second, then a packet, a pause of two and another one
        t.silence_to(RATE);
        t.put(RATE + 90, &[ONE; 480]);
        assert_eq!((t.end(), loud(&t, 0, RATE * 2)), (RATE + 480, 480), "a hair from its place is still its place");
        t.put(RATE * 3, &[ONE; 480]);
        assert_eq!((t.end(), loud(&t, RATE * 2, RATE * 3), loud(&t, RATE * 3, RATE * 4)), (RATE * 3 + 480, 0, 480));
        // it arrives after its place was filled with silence: only what still fits
        t.silence_to(RATE * 4 + 2000);
        t.put(RATE * 4, &[ONE; 4800]);
        assert_eq!((t.end(), loud(&t, RATE * 4, RATE * 5)), (RATE * 4 + 4800, 2800));
        t.put(RATE, &[ONE; 480]);
        assert_eq!(t.end(), RATE * 4 + 4800, "from the past: nothing");
        // out of what is kept there is silence
        assert_eq!(t.take(-10, 0).len(), 10);
        assert_eq!(loud(&t, RATE * 100, RATE * 101), 0);
    }
    #[test]
    fn it_does_not_grow_nor_drift() {
        let mut t = Track::new(1.0);
        t.silence_to(RATE * 3600 * 8);
        assert!((t.data.len() as i64, t.end()) == (RATE, RATE * 3600 * 8), "the PC slept");
        // a device 200 parts in a million faster than the clock, for ten minutes
        let mut t = Track::new(1.0);
        let mut worst = 0;
        for n in 0..60_000i64 {
            let at = (n as f64 * 480.0 / 1.0002) as i64;
            t.put(at, &[ONE; 480]);
            worst = worst.max((t.end() - at - 480).abs());
        }
        assert!(worst <= DRIFT + 2, "{worst} samples away");
        assert_eq!(loud(&t, t.end() - RATE, t.end()), RATE as usize, "and without holes");
    }
    fn tone(shape: Shape, seconds: f64) -> Vec<u8> {
        (0..(f64::from(shape.rate) * seconds) as usize).flat_map(|n| {
            let v = (n as f64 / f64::from(shape.rate) * 440.0 * std::f64::consts::TAU).sin() as f32 * 0.5;
            (0..shape.channels).flat_map(move |c| {
                let v = if c < 2 { v } else { 0.0 };
                if shape.float { v.to_le_bytes().to_vec() } else if shape.bits == 24 { ((v * 8_388_607.0) as i32).to_le_bytes()[..3].to_vec() } else { ((v * 32767.0) as i16).to_le_bytes().to_vec() }
            })
        }).collect()
    }
    /// Any device gives the same tone: same length, same pitch, same strength and no clicks between packets.
    #[test]
    fn every_kind_of_device() {
        for shape in [Shape { rate: 48_000, channels: 2, bits: 32, float: true }, Shape { rate: 44_100, channels: 2, bits: 16, float: false }, Shape { rate: 96_000, channels: 8, bits: 32, float: true }, Shape { rate: 16_000, channels: 1, bits: 16, float: false }, Shape { rate: 192_000, channels: 2, bits: 24, float: false }] {
            let b = tone(shape, 1.0);
            let packet = shape.rate as usize / 100 * shape.channels * usize::from(shape.bits / 8);
            let mut r = Rate::new(shape.rate);
            let out: Vec<Frame> = b.chunks(packet).flat_map(|p| r.turn(&shape.stereo(p))).collect();
            assert!((out.len() as i64 - RATE).abs() < 16, "{shape:?}: {}", out.len());
            let turns = out.windows(2).filter(|w| w[0][0] < 0 && w[1][0] >= 0).count();
            assert!((438..=441).contains(&turns), "{shape:?}: {turns} Hz");
            let top = out.iter().map(|f| f[1].abs()).max().unwrap();
            assert!((16_000..16_800).contains(&top), "{shape:?}: {top}");
            let step = out.windows(2).map(|w| (i32::from(w[1][0]) - i32::from(w[0][0])).abs()).max().unwrap();
            assert!(step < 1100, "{shape:?}: a click of {step}");
        }
        let six = Shape { rate: 48_000, channels: 6, bits: 32, float: true };
        let f: Vec<u8> = [0.1f32, 0.2, 0.3, 0.9, 0.0, 0.1].iter().flat_map(|x| x.to_le_bytes()).collect();
        let s = six.stereo(&f)[0];
        assert!((s[0] - 0.312).abs() < 0.001 && (s[1] - 0.483).abs() < 0.001, "{s:?}");
    }
    #[test]
    fn the_microphone_over_the_game() {
        let mut a = [[30_000, -30_000], [5, 5]];
        mix(&mut a, &[[10_000, -10_000], [1, 2]]);
        assert_eq!((a, bytes(&a[1..])), ([[32767, -32768], [6, 7]], vec![6, 0, 7, 0]));
    }
    #[test]
    fn the_clock() {
        let c = Clock::start();
        std::thread::sleep(Duration::from_millis(30));
        assert!((0.02..1.0).contains(&c.now()) && (c.sample(ticks()) - (c.now() * RATE as f64) as i64).abs() < 480);
        let zero = c.zero();
        std::thread::sleep(Duration::from_millis(50));
        assert!((c.zero() - zero).abs() < 20_000);
    }
}
