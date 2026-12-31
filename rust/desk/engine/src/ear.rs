//! The sound of the PC as it is heard, as the height of `n` bars: for the lines of the wallpaper and for the player.
//! It is measured and forgotten: nothing is kept. In silence only the meter of the volume panel of Windows is asked, and
//! nothing is opened, so that the PC may sleep.
use desk_model::shell::{Gain, bands};
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::core::*;

const WINDOW: usize = 2048;
/// Quieter than this is silence.
const QUIET: f32 = 0.0006;
/// How long a silence between two songs may be.
const PAUSE: Duration = Duration::from_secs(3);

/// For ever, on a thread of its own. `told` hears zeros once when the sound ends.
pub fn listen(n: usize, want: impl Fn() -> bool, mut told: impl FnMut(&[f32])) {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut out: Option<(Instant, IMMDevice, IAudioMeterInformation)> = None;
    loop {
        if !want() {
            std::thread::sleep(Duration::from_millis(400));
            continue;
        }
        // the person may change to the headset
        if out.as_ref().is_none_or(|o| o.0.elapsed().as_secs() >= 5) {
            out = speaker().ok().map(|(d, m)| (Instant::now(), d, m));
        }
        let Some((_, d, m)) = &out else {
            std::thread::sleep(Duration::from_secs(2));
            continue;
        };
        match unsafe { m.GetPeakValue() } {
            Ok(p) if p > QUIET => {
                let _ = hear(d, n, &want, &mut told);
                told(&vec![0.0; n]);
                out = None;
            }
            Ok(_) => std::thread::sleep(Duration::from_millis(90)),
            Err(_) => out = None,
        }
        // whatever went wrong does not go round and round
        if out.is_none() {
            std::thread::sleep(Duration::from_millis(90));
        }
    }
}
fn speaker() -> Result<(IMMDevice, IAudioMeterInformation)> {
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let d = e.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let m = d.Activate(CLSCTX_ALL, None)?;
        Ok((d, m))
    }
}
/// Which one it is, as Windows names it.
fn name(d: &IMMDevice) -> Option<String> {
    unsafe {
        let p = d.GetId().ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s
    }
}
/// Until nobody wants it, a silence, or the sound of the PC goes to another one. Not at fixed times: the lines would fall
/// to the ground in the middle of a song.
fn hear(d: &IMMDevice, n: usize, want: &impl Fn() -> bool, told: &mut impl FnMut(&[f32])) -> Result<()> {
    unsafe {
        let c: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
        let f = c.GetMixFormat()?;
        let (rate, channels, bits) = ((*f).nSamplesPerSec, usize::from((*f).nChannels), (*f).wBitsPerSample);
        let r = c.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 2_000_000, 0, f, None);
        CoTaskMemFree(Some(f.cast()));
        r?;
        if bits != 32 || channels == 0 {
            return Ok(()); // the mixer of Windows always works with these
        }
        let take: IAudioCaptureClient = c.GetService()?;
        c.Start()?;
        let mut last = vec![0.0f32; WINDOW];
        let mut bars = vec![0.0f32; n];
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let (me, mut looked) = (name(d), Instant::now());
        let (mut heard, mut gain, mut seen) = (Instant::now(), Gain::default(), Instant::now());
        while want() && heard.elapsed() < PAUSE {
            if looked.elapsed().as_secs() >= 5 {
                looked = Instant::now();
                if all.GetDefaultAudioEndpoint(eRender, eConsole).is_ok_and(|d| name(&d) != me) {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(16));
            let mut some = false;
            while take.GetNextPacketSize()? > 0 {
                let (mut p, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                take.GetBuffer(&mut p, &mut frames, &mut flags, None, None)?;
                let quiet = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                let s = std::slice::from_raw_parts(p.cast::<f32>(), if quiet { 0 } else { frames as usize * channels });
                last.extend(s.chunks_exact(channels).map(|c| c.iter().sum::<f32>() / channels as f32));
                if quiet {
                    last.extend(std::iter::repeat_n(0.0, frames as usize));
                }
                some = true;
                take.ReleaseBuffer(frames)?;
            }
            if !some && heard.elapsed() > Duration::from_millis(60) {
                last.extend([0.0; 768]);
            }
            let cut = last.len() - WINDOW;
            last.drain(..cut);
            if last.iter().any(|x| x.abs() > QUIET) {
                heard = Instant::now();
            }
            let k = gain.see(last.iter().fold(0.0, |m, x| m.max(x.abs())), seen.elapsed().as_secs_f32());
            seen = Instant::now();
            let near: Vec<f32> = last.iter().map(|x| x * k).collect();
            for (b, v) in bars.iter_mut().zip(bands(&near, rate as f32, n)) {
                *b = if v > *b { *b + (v - *b) * 0.55 } else { (*b - 0.028).max(v) };
            }
            told(&bars);
        }
        c.Stop()
    }
}
