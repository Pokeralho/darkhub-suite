//! ffmpeg that puts pieces and sound in one MP4 without encoding the picture again. Picture and sound come with places on the same
//! clock, so they stay together however late each one arrives.
use crate::{R, ff, say};
use dh_core::user::Kid;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_OUTBOUND};
use windows::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT};
use windows::core::HSTRING;

/// ffmpeg reads the sound from here. Only this program can write in it, and its name cannot be guessed.
fn pipe() -> R<(String, File)> {
    use std::os::windows::io::FromRawHandle;
    let mut r = [0; 16];
    getrandom::fill(&mut r).map_err(|e| crate::Say::from(e.to_string()))?;
    let name = format!(r"\\.\pipe\darkhub-clips-{:032x}", u128::from_le_bytes(r));
    // SAFETY: a valid name; the handle is owned by the file from here on
    unsafe {
        let h = CreateNamedPipeW(&HSTRING::from(&name), PIPE_ACCESS_OUTBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, 1, 1 << 18, 0, 0, None);
        if h.is_invalid() {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok((name, File::from_raw_handle(h.0)))
    }
}

pub struct Joiner {
    kid: Kid,
    video: Sender<File>,
    sound: Vec<(String, Sender<Vec<u8>>)>,
    words: std::thread::JoinHandle<String>,
}
impl Joiner {
    /// `long`: a recording, which is written in fragments, so that a power cut or a blue screen only loses its last second. A clip is
    /// made in one go and gets its index at the beginning, which plays at once from a link.
    pub fn start(out: &Path, long: bool, tracks: usize, hevc: bool) -> R<Self> {
        let mut c = ff::command()?;
        // a third of a second is enough to know the picture; by itself it would wait for five before it writes anything
        c.args(["-loglevel", "error", "-y", "-thread_queue_size", "512", "-analyzeduration", "300000", "-f", "mpegts", "-i", "pipe:0"]);
        let (mut sound, mut maps) = (vec![], vec!["-map".to_string(), "0:v".into()]);
        for n in 0..tracks {
            let (name, mut p) = pipe()?;
            c.args(["-thread_queue_size", "512", "-f", "s16le", "-ar", "48000", "-ac", "2", "-i", &name]);
            maps.extend(["-map".into(), format!("{}:a", n + 1), format!("-metadata:s:a:{n}"), format!("title={}", ["PC", "Mic"][n.min(1)])]);
            let (tx, rx) = channel::<Vec<u8>>();
            std::thread::spawn(move || {
                use std::os::windows::io::AsRawHandle;
                // SAFETY: the pipe lives in this thread. An error says that ffmpeg is already there.
                let _ = unsafe { ConnectNamedPipe(windows::Win32::Foundation::HANDLE(p.as_raw_handle()), None) };
                for b in rx {
                    if p.write_all(&b).is_err() {
                        return; // ffmpeg ended, and `finish` says why
                    }
                }
                let _ = p.flush(); // waits until it was read: closing a pipe throws away what is still in it
            });
            sound.push((name, tx));
        }
        c.args(maps).args(["-c:v", "copy"]);
        if hevc {
            c.args(["-tag:v", "hvc1"]);
        }
        c.args(["-c:a", "aac", "-b:a", "160k", "-movflags", if long { "+frag_keyframe+empty_moov+default_base_moof" } else { "+faststart" }, "-f", "mp4"]).arg(out);
        // not in a group: when DarkHub dies its input ends, and it closes the file as it should
        let mut kid = dh_core::proc::start(&mut c)?;
        let (mut input, mut err) = (kid.stdin.take().expect("piped"), kid.stderr.take().expect("piped"));
        let words = std::thread::spawn(move || {
            let mut b = vec![];
            let _ = (&mut err).take(1 << 16).read_to_end(&mut b);
            let _ = std::io::copy(&mut err, &mut std::io::sink());
            String::from_utf8_lossy(&b).into_owned()
        });
        let (video, rx) = channel::<File>();
        std::thread::spawn(move || {
            for mut f in rx {
                if std::io::copy(&mut f, &mut input).is_err() {
                    return;
                }
            }
        });
        Ok(Self { kid, video, sound, words })
    }
    /// One piece and the sound of the same time in each track. It does not wait. The piece is open already: it may be deleted now.
    pub fn feed(&self, piece: File, sound: Vec<Vec<u8>>) {
        let _ = self.video.send(piece);
        for (s, b) in self.sound.iter().zip(sound) {
            let _ = s.1.send(b);
        }
    }
    pub fn dead(&self) -> bool {
        !matches!(self.kid.try_wait(), Ok(None))
    }
    /// No more pieces: waits until the file is whole.
    pub fn finish(self, limit: Duration) -> R<()> {
        let Self { kid, video, sound, words } = self;
        drop(video);
        let names: Vec<String> = sound.into_iter().map(|s| s.0).collect(); // and with it what sends the sound
        let t = Instant::now();
        let code = loop {
            if let Some(c) = kid.try_wait()? {
                break Some(c);
            }
            if t.elapsed() > limit {
                kid.kill();
                break None;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        for n in names {
            let _ = File::open(n); // lets go of a thread whose pipe nobody ever opened
        }
        let words = words.join().unwrap_or_default();
        match code {
            Some(0) => Ok(()),
            Some(_) if words.contains("No space left") => Err(say!("O disco encheu.", "The disk is full.")),
            Some(_) => Err(say!("O vídeo não pôde ser montado ({}).", "The video could not be put together ({}).", ff::last_line(&words))),
            None => Err(say!("O disco demorou demais para gravar o vídeo.", "The disk took too long to write the video.")),
        }
    }
}
