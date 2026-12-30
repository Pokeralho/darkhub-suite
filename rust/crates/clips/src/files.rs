//! The folder of the clips: names, what is there, and what is done with a file.
use crate::{R, Say, say};
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::Win32::Foundation::{CloseHandle, GlobalFree, HANDLE, HWND};
use windows::Win32::Storage::FileSystem::*;
use windows::core::{HSTRING, PCWSTR, PWSTR};

/// While it is being written. Not a video yet for anybody else.
pub const PART: &str = "part";
/// While a finished one is written again, whole or smaller. The one it comes from is still there.
pub const HALF: &str = "half";
/// Below this the recording stops: Windows and games need the rest.
pub const ROOM: u64 = 2 << 30;

fn win(e: windows::core::Error) -> Say {
    e.message().into()
}

/// `Videos\DarkHub`, wherever the person keeps their videos.
pub fn home() -> PathBuf {
    use windows::Win32::UI::Shell::{FOLDERID_Videos, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    // SAFETY: Windows gives a text that is freed here
    let known = unsafe {
        SHGetKnownFolderPath(&FOLDERID_Videos, KF_FLAG_DEFAULT, None).ok().and_then(|p| {
            let s = p.to_string().ok();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0.cast()));
            s
        })
    };
    known.map_or_else(|| PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("Videos"), PathBuf::from).join("DarkHub")
}
/// What is free for the person on the drive of a folder, also of one that is not there yet.
pub fn free(dir: &Path) -> Option<u64> {
    let there = dir.ancestors().find(|d| d.is_dir())?;
    let mut n = 0;
    // SAFETY: a folder and a number of ours
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(there), Some(&mut n), None, None) }.ok()?;
    Some(n)
}

/// Only what a file name can have, and not too long.
pub fn clean(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { ' ' } else { c }).filter(|c| !matches!(c, '™' | '®' | '©')).collect();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let s: String = s.chars().take(80).collect();
    let s = s.trim_matches([' ', '.']).to_string();
    // names that belong to Windows since 1981
    let stem = s.split('.').next().unwrap_or_default().trim().to_uppercase();
    let taken = ["CON", "PRN", "AUX", "NUL"].contains(&&*stem) || stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit());
    if taken { format!("{s}_") } else { s }
}
/// `name.mp4`, or `name (2).mp4`: never one that is there, finished or being written.
pub fn vacant(dir: &Path, name: &str) -> PathBuf {
    (1u32..).map(|n| dir.join(if n == 1 { format!("{name}.mp4") } else { format!("{name} ({n}).mp4") })).find(|p| !p.exists() && !part_of(p).exists() && !half_of(p).exists()).expect("numbers do not end")
}
/// The same, and taken at once: two cuts of a clip may begin together, and so may a recording and the last seconds. Gives the name and
/// the file to write.
pub fn claim(dir: &Path, name: &str, ending: &str) -> std::io::Result<(PathBuf, PathBuf)> {
    loop {
        let to = vacant(dir, name);
        let file = to.with_extension(format!("mp4.{ending}"));
        match std::fs::File::create_new(&file) {
            Ok(_) => return Ok((to, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
}
/// Beside the finished video, so that finishing is only a new name.
pub fn part_of(mp4: &Path) -> PathBuf {
    mp4.with_extension(format!("mp4.{PART}"))
}
pub fn half_of(mp4: &Path) -> PathBuf {
    mp4.with_extension(format!("mp4.{HALF}"))
}

/// The name when what is in front is Windows or DarkHub.
pub fn nothing(pt: bool) -> &'static str {
    if pt { "Tela" } else { "Screen" }
}
/// The program in front, as its maker calls it.
pub fn in_front(pt: bool) -> String {
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let none = || String::from(nothing(pt));
    // SAFETY: handles are closed here, and the buffers are ours
    let exe = unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        if pid <= 4 || pid == std::process::id() {
            return none();
        }
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return none() };
        let (mut b, mut n) = ([0u16; 1024], 1024);
        let r = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n);
        let _ = CloseHandle(p);
        if r.is_err() {
            return none();
        }
        PathBuf::from(String::from_utf16_lossy(&b[..n as usize]))
    };
    if std::env::var("SystemRoot").is_ok_and(|w| of_windows(&exe, &w)) { none() } else { title(&exe) }
}
/// A PC that came from an older Windows says `C:\WINDOWS` here and `C:\Windows` there.
fn of_windows(exe: &Path, root: &str) -> bool {
    Path::new(&exe.to_string_lossy().to_lowercase()).starts_with(root.to_lowercase())
}
/// What a program says that it is, else the name of its file.
fn title(exe: &Path) -> String {
    let file = exe.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    // engines put their own name there
    let said = version_text(exe).map(|s| clean(&s)).filter(|s| s.chars().count() > 1 && !["UnrealGame", "Unreal Engine", "BootstrapPackagedGame"].contains(&&**s));
    said.unwrap_or_else(|| clean(file.strip_suffix("-Win64-Shipping").unwrap_or(&file)))
}
fn version_text(exe: &Path) -> Option<String> {
    let f = HSTRING::from(exe);
    // SAFETY: the pointers that Windows gives point into `b`, which lives until the end
    unsafe {
        let n = GetFileVersionInfoSizeW(&f, None);
        let mut b = vec![0u8; n as usize];
        GetFileVersionInfoW(&f, None, n, b.as_mut_ptr().cast()).ok()?;
        let ask = |k: &str| {
            let (mut p, mut n) = (std::ptr::null_mut(), 0);
            (VerQueryValueW(b.as_ptr().cast(), &HSTRING::from(k), &mut p, &mut n).as_bool() && n > 0).then_some((p, n))
        };
        let (p, n) = ask(r"\VarFileInfo\Translation")?;
        if n < 4 {
            return None;
        }
        let l = *p.cast::<[u16; 2]>();
        ["ProductName", "FileDescription"].into_iter().find_map(|k| {
            let (p, n) = ask(&format!(r"\StringFileInfo\{:04x}{:04x}\{k}", l[0], l[1]))?;
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p.cast::<u16>(), n as usize));
            Some(s.trim_matches(['\0', ' ']).to_string()).filter(|s| !s.is_empty())
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub file: PathBuf,
    pub size: u64,
    /// Seconds since 1970.
    pub at: i64,
}
impl Clip {
    pub fn name(&self) -> String {
        self.file.file_stem().unwrap_or_default().to_string_lossy().into_owned()
    }
}
/// The videos of the folder, the newest first.
pub fn list(dir: &Path) -> Vec<Clip> {
    let mut l: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| {
        let file = e.path();
        let m = e.metadata().ok().filter(|m| m.is_file() && m.len() > 0)?;
        let video = file.extension().is_some_and(|x| ["mp4", "mkv", "mov"].iter().any(|v| x.eq_ignore_ascii_case(v)));
        let at = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
        video.then_some(Clip { file, size: m.len(), at })
    }).collect();
    l.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.file.cmp(&a.file)));
    l
}
/// Files with this ending that a crash or a power cut left in the middle: nobody is writing them any more.
pub fn left(dir: &Path, ending: &str) -> Vec<PathBuf> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().ends_with(&format!(".mp4.{ending}")) && std::fs::File::options().read(true).write(true).share_mode(0).open(p).is_ok()).collect()
}

pub fn rename(file: &Path, name: &str) -> R<PathBuf> {
    let name = clean(name);
    if name.is_empty() {
        return Err(say!("Escreva um nome.", "Write a name."));
    }
    let mut to = file.with_file_name(&name);
    if let Some(x) = file.extension() {
        to.as_mut_os_string().push(".");
        to.as_mut_os_string().push(x);
    }
    if to == file {
        return Ok(to);
    }
    // refuses when there is one with that name; only upper and lower case may change
    let same = to.as_os_str().eq_ignore_ascii_case(file.as_os_str());
    if to.exists() && !same {
        return Err(say!("Já existe um vídeo com esse nome.", "There is a video with that name already."));
    }
    // SAFETY: two valid paths
    unsafe { MoveFileExW(&HSTRING::from(file), &HSTRING::from(&*to), MOVE_FILE_FLAGS(0)) }.map_err(|e| if e.code().0 as u32 == 0x8007_0020 { say!("O vídeo está aberto em outro programa. Feche ele e tente de novo.", "The video is open in another program. Close it and try again.") } else { win(e) })?;
    Ok(to)
}

/// To the Recycle Bin. Where there is none (a USB drive), Windows asks before deleting for good.
pub fn recycle(file: &Path) -> R<()> {
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
    use windows::Win32::UI::Shell::*;
    let file = file.to_path_buf();
    std::thread::spawn(move || {
        // SAFETY: on its own thread; every object of COM dies before CoUninitialize
        let r = unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().map_err(win)?;
            let r = (|| {
                let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
                op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING | FOFX_EARLYFAILURE | FOFX_RECYCLEONDELETE)?;
                let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(&*file), None)?;
                op.DeleteItem(&item, None)?;
                op.PerformOperations()
            })();
            CoUninitialize();
            r
        };
        r.map_err(win)?;
        if file.exists() { Err(say!("O vídeo continua lá: está aberto em outro programa, ou você cancelou.", "The video is still there: it is open in another program, or you cancelled.")) } else { Ok(()) }
    }).join().unwrap_or_else(|_| Err(say!("O Windows não respondeu.", "Windows did not answer.")))
}

/// The file itself on the clipboard: pasting it in a chat or a folder puts the video there.
pub fn copy(file: &Path) -> R<()> {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    let b = dropped(file);
    // SAFETY: the memory is ours until the clipboard takes it
    unsafe {
        let m = GlobalAlloc(GMEM_MOVEABLE, b.len()).map_err(win)?;
        let p = GlobalLock(m);
        if !p.is_null() {
            std::ptr::copy_nonoverlapping(b.as_ptr(), p.cast(), b.len());
            let _ = GlobalUnlock(m);
        }
        let open = (0..20).any(|n| n > 0 && { std::thread::sleep(Duration::from_millis(25)); false } || OpenClipboard(Some(HWND(dh_core::sys::window() as *mut _))).is_ok());
        let put = open && EmptyClipboard().is_ok() && SetClipboardData(15, Some(HANDLE(m.0))).is_ok(); // CF_HDROP
        if open {
            let _ = CloseClipboard();
        }
        if !put {
            let _ = GlobalFree(Some(m));
            return Err(say!("Outro programa está usando a área de transferência. Tente de novo.", "Another program is using the clipboard. Try again."));
        }
    }
    Ok(())
}
/// DROPFILES: where the names begin, no place on the screen, wide letters; then the name and two zeros.
fn dropped(file: &Path) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    let head = [20u32, 0, 0, 0, 1];
    head.iter().flat_map(|n| n.to_le_bytes()).chain(file.as_os_str().encode_wide().chain([0, 0]).flat_map(u16::to_le_bytes)).collect()
}

/// A short sound for who has a game in front: up when it begins or was kept, down when it ends.
pub fn cue(up: bool) {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT};
    let b = cue_wav(up);
    // SAFETY: it plays to the end before the memory goes
    unsafe { _ = PlaySoundW(PCWSTR(b.as_ptr().cast()), None, SND_MEMORY | SND_NODEFAULT) };
}
fn cue_wav(up: bool) -> Vec<u8> {
    const RATE: u32 = 44_100;
    let notes = if up { [660.0f32, 990.0] } else { [660.0, 440.0] };
    let n = RATE / 11;
    let pcm: Vec<u8> = notes.iter().flat_map(|f| (0..n).flat_map(move |i| {
        let t = i as f32 / RATE as f32;
        let env = (t / 0.004).min(1.0) * (-t / 0.03).exp();
        (((t * f * std::f32::consts::TAU).sin() * env * 6500.0) as i16).to_le_bytes()
    })).collect();
    let mut b = b"RIFF".to_vec();
    b.extend((36 + pcm.len() as u32).to_le_bytes());
    b.extend(b"WAVEfmt ");
    [16, 1 << 16 | 1, RATE, RATE * 2, 16 << 16 | 2].iter().for_each(|v: &u32| b.extend(v.to_le_bytes()));
    b.extend(b"data");
    b.extend((pcm.len() as u32).to_le_bytes());
    b.extend(pcm);
    b
}

/// The folder of the pieces. Its lock lives as long as this value, and the next start erases every one that nobody holds.
pub struct Pieces {
    pub dir: PathBuf,
    held: Option<std::fs::File>,
}
const NAME: &str = "DarkHub-clips-";
impl Pieces {
    pub fn new(root: &Path) -> std::io::Result<Self> {
        use std::os::windows::fs::OpenOptionsExt;
        let mut r = [0; 8];
        getrandom::fill(&mut r).map_err(|e| std::io::Error::other(e.to_string()))?;
        let dir = root.join(format!("{NAME}{:016x}", u64::from_le_bytes(r)));
        std::fs::create_dir(&dir)?;
        let held = std::fs::File::options().write(true).create_new(true).share_mode(0).open(dir.join("lock"))?;
        Ok(Self { dir, held: Some(held) })
    }
    pub fn sweep(root: &Path) {
        use std::os::windows::fs::OpenOptionsExt;
        for d in std::fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path()) {
            let ours = d.file_name().and_then(|n| n.to_str()?.strip_prefix(NAME).map(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit()))) == Some(true);
            // a link with this name is not one of ours, and is not followed
            if ours && d.symlink_metadata().is_ok_and(|m| m.is_dir()) && std::fs::File::options().write(true).share_mode(0).open(d.join("lock")).is_ok() {
                let _ = std::fs::remove_dir_all(d);
            }
        }
    }
}
impl Drop for Pieces {
    fn drop(&mut self) {
        self.held = None;
        // ffmpeg may hold the last one for a moment more
        for _ in 0..20 {
            if std::fs::remove_dir_all(&self.dir).is_ok() || !self.dir.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    /// A folder of a test, erased at the end.
    pub struct Temp(pub PathBuf);
    impl Temp {
        pub fn new() -> Self {
            let mut r = [0; 8];
            getrandom::fill(&mut r).unwrap();
            let d = std::env::temp_dir().join(format!("dh-clips-test-{:016x}", u64::from_le_bytes(r)));
            std::fs::create_dir_all(&d).unwrap();
            Self(d)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            // ffmpeg may hold a file for a moment more, also after a test that failed
            for _ in 0..50 {
                if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }

    #[test]
    fn names() {
        for (exe, is) in [(r"C:\Windows\explorer.exe", true), (r"C:\WINDOWS\System32\cmd.exe", true), (r"C:\Windows.old\a.exe", false), (r"D:\Games\a.exe", false)] {
            assert_eq!((of_windows(Path::new(exe), r"C:\WINDOWS"), of_windows(Path::new(exe), r"C:\Windows")), (is, is), "{exe}");
        }
        for (a, b) in [("Half-Life 2: Deathmatch™", "Half-Life 2 Deathmatch"), ("a/b\\c?*\"<>|", "a b c"), (" . x. ", "x"), ("con", "con_"), ("COM1.x", "COM1.x_"), ("Come", "Come"), ("\n\t", ""), ("Ação ♥", "Ação ♥")] {
            assert_eq!(clean(a), b, "{a:?}");
        }
        assert_eq!(clean(&"é".repeat(300)).chars().count(), 80);
        let t = Temp::new();
        assert_eq!(vacant(&t.0, "a"), t.0.join("a.mp4"));
        std::fs::write(part_of(&t.0.join("a.mp4")), "x").unwrap();
        std::fs::write(t.0.join("a (2).mp4"), "x").unwrap();
        assert_eq!(vacant(&t.0, "a"), t.0.join("a (3).mp4"), "one being written counts");
        // two cuts of one clip at the same time never share a file
        let l: Vec<_> = std::thread::scope(|s| (0..8).map(|_| s.spawn(|| claim(&t.0, "a", PART).unwrap())).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).collect());
        assert!(l.iter().enumerate().all(|(n, a)| a.1.exists() && l[..n].iter().all(|b| a.0 != b.0)), "{l:?}");
        assert!(claim(&t.0.join("none"), "a", PART).is_err());
        assert_eq!(part_of(Path::new(r"D:\v\Dr. X 1.2.mp4")), Path::new(r"D:\v\Dr. X 1.2.mp4.part"));
        assert!(!in_front(true).is_empty());
        assert_eq!(title(Path::new(r"C:\none\Pal-Win64-Shipping.exe")), "Pal");
        assert!(version_text(&PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("explorer.exe")).unwrap().contains("Windows"));
    }
    #[test]
    fn the_folder() {
        let t = Temp::new();
        for (n, b) in [("b.mp4", "12"), ("a.MKV", "123"), ("x.txt", "1"), ("empty.mp4", ""), ("half.mp4.part", "1")] {
            std::fs::write(t.0.join(n), b).unwrap();
        }
        let old = std::fs::File::options().write(true).open(t.0.join("b.mp4")).unwrap();
        old.set_modified(std::time::SystemTime::now() - Duration::from_secs(500)).unwrap();
        drop(old);
        assert_eq!(list(&t.0).iter().map(|c| (c.name(), c.size)).collect::<Vec<_>>(), [("a".into(), 3), ("b".into(), 2)]);
        assert!(list(&t.0.join("none")).is_empty());
        // one being written is not a leftover
        assert_eq!(left(&t.0, PART).len(), 1);
        let held = std::fs::File::options().append(true).open(t.0.join("half.mp4.part")).unwrap();
        assert!(left(&t.0, PART).is_empty());
        drop(held);
        let f = t.0.join("b.mp4");
        assert!(rename(&f, " ?? ").is_err());
        std::fs::write(t.0.join("c.mp4"), "1").unwrap();
        assert!(rename(&f, "C").is_err() && f.exists());
        let g = rename(&f, "B: 1.2").unwrap();
        assert!(g == t.0.join("B 1.2.mp4") && g.exists() && !f.exists());
        assert!(rename(&g, "b 1.2").unwrap().exists());
        assert!(free(&t.0.join(r"not\there")).unwrap() > 0);
        assert!(home().ends_with("DarkHub"));
    }
    #[test]
    fn pieces_are_erased_now_or_at_the_next_start() {
        let t = Temp::new();
        let a = Pieces::new(&t.0).unwrap();
        let mut b = Pieces::new(&t.0).unwrap();
        b.held = None; // its DarkHub died
        let dead = b.dir.clone();
        std::mem::forget(b);
        std::fs::write(dead.join("p1.ts"), "x").unwrap();
        std::fs::create_dir(t.0.join("DarkHub-clips-photos")).unwrap();
        Pieces::sweep(&t.0);
        assert!(!dead.exists() && a.dir.exists() && t.0.join("DarkHub-clips-photos").exists());
        let d = a.dir.clone();
        drop(a);
        assert!(!d.exists());
    }
    #[test]
    fn what_goes_to_the_clipboard_and_the_sound() {
        let b = dropped(Path::new("C:\\é.mp4"));
        assert_eq!((b[0], b[16], &b[20..24], &b[b.len() - 4..]), (20, 1, &[b'C', 0, b':', 0][..], &[0; 4][..]));
        assert!(b.len() == 20 + 2 * 8 + 4);
        for up in [true, false] {
            let w = cue_wav(up);
            assert_eq!(u32::from_le_bytes(w[4..8].try_into().unwrap()) as usize + 8, w.len());
        }
    }
    #[test]
    #[ignore = "changes the clipboard and the Recycle Bin: only in the VM"]
    fn vm_a_clip_is_copied_and_recycled() {
        dh_core::sys::only_in_vm();
        let t = Temp::new();
        let f = t.0.join("a.mp4");
        std::fs::write(&f, "x").unwrap();
        copy(&f).unwrap();
        let there = dh_core::proc::ps("(Get-Clipboard -Format FileDropList).FullName", Duration::from_secs(20)).unwrap();
        assert!(there.trim().ends_with("a.mp4"), "{there}");
        recycle(&f).unwrap();
        assert!(!f.exists());
        cue(true);
    }
}
