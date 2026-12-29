//! Puts DarkOS on the disk: partitions, the files of the image, what starts it, and what the first logon needs.
use crate::disk::{Disk, Layout, Letters};
use crate::pc;
use std::io::{Read as _, Write as _};
use std::os::windows::{io::AsRawHandle as _, process::CommandExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering::Relaxed};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Phase {
    Disk,
    /// DISM reads the whole image before it copies: a bad pendrive shows here.
    Check,
    Copy,
    Drivers,
    Boot,
    Finish,
}
/// Where each phase begins in the whole, and the last one ends.
const STEPS: [(Phase, f32); 6] = [(Phase::Disk, 0.0), (Phase::Check, 0.03), (Phase::Copy, 0.25), (Phase::Drivers, 0.90), (Phase::Boot, 0.94), (Phase::Finish, 0.97)];

#[derive(Default)]
pub struct Progress {
    phase: AtomicU8,
    part: AtomicU32,
}
impl Progress {
    pub fn set(&self, p: Phase, part: f32) {
        self.phase.store(p as u8, Relaxed);
        self.part.store((part.clamp(0.0, 1.0) * 1000.0) as u32, Relaxed);
    }
    pub fn phase(&self) -> Phase {
        STEPS[self.phase.load(Relaxed) as usize].0
    }
    pub fn all(&self) -> f32 {
        let n = self.phase.load(Relaxed) as usize;
        let (from, to) = (STEPS[n].1, STEPS.get(n + 1).map_or(1.0, |s| s.1));
        from + (to - from) * self.part.load(Relaxed) as f32 / 1000.0
    }
}

pub struct Failure {
    /// For the person.
    pub text: String,
    /// The disk is no longer as it was.
    pub touched: bool,
}
type Done<T = ()> = Result<T, String>;

pub struct Work {
    pub disk: Disk,
    pub layout: Layout,
    /// Folders of drivers that were loaded for the disk to appear: Windows needs them to start.
    pub drivers: Vec<PathBuf>,
    /// The root of the installation media.
    pub media: PathBuf,
}

pub fn log_file() -> PathBuf {
    std::env::temp_dir().join("DarkOS-Setup.log")
}
pub fn log(line: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log_file()) {
        let _ = writeln!(f, "{line}");
    }
}

const HIDDEN: u32 = 0x0800_0000;
fn command(exe: impl AsRef<Path>, args: &[&str]) -> Command {
    let mut c = Command::new(exe.as_ref());
    c.args(args).creation_flags(HIDDEN).stdin(Stdio::null());
    c
}
/// Runs a program of Windows to its end. What it said goes to the log.
fn run(exe: impl AsRef<Path>, args: &[&str]) -> Done<String> {
    let exe = exe.as_ref();
    log(&format!("> {} {}", exe.display(), args.join(" ")));
    let o = command(exe, args).output().map_err(|e| format!("{}: {e}", exe.display()))?;
    let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    log(&format!("{}\n= {:?}", said.trim(), o.status.code()));
    if o.status.success() { Ok(said) } else { Err(format!("{} {}", exe.file_stem().unwrap_or_default().to_string_lossy(), o.status.code().unwrap_or(-1))) }
}
fn diskpart(script: &str) -> Done<String> {
    let f = std::env::temp_dir().join("darkos-disk.txt");
    std::fs::write(&f, script).map_err(|e| e.to_string())?;
    log(script);
    run("diskpart.exe", &["/s", &f.to_string_lossy()])
}

/// How many bytes Windows says it can take from the end of a partition. None: it did not say.
pub fn can_give(disk: u32, part: u32) -> Option<u64> {
    let said = diskpart(&format!("select disk {disk}\nselect partition {part}\nshrink querymax\nexit\n")).ok()?;
    megabytes(&said).map(|mb| mb * crate::disk::MB)
}
/// `... : 207 GB (212234 MB)`, in any language.
fn megabytes(said: &str) -> Option<u64> {
    let words: Vec<&str> = said.split(|c: char| c.is_whitespace() || c == '(' || c == ')').filter(|w| !w.is_empty()).collect();
    words.windows(2).rev().find(|w| w[1] == "MB").and_then(|w| w[0].parse().ok())
}

pub fn load_driver(dir: &Path) -> usize {
    let mut found = 0;
    let mut dirs = vec![(dir.to_path_buf(), 0)];
    while let Some((d, deep)) = dirs.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() && deep < 4 {
                dirs.push((p, deep + 1));
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("inf")) && run("drvload.exe", &[&p.to_string_lossy()]).is_ok() {
                found += 1;
            }
        }
    }
    found
}

pub fn image(media: &Path) -> Option<PathBuf> {
    ["install.esd", "install.wim"].iter().map(|f| media.join("sources").join(f)).find(|p| p.exists())
}

pub fn install(w: &Work, p: &Progress) -> Result<(), Failure> {
    let before = |text: &str| Failure { text: text.into(), touched: false };
    let after = |text: &str, why: String| {
        log(&format!("! {why}"));
        Failure { text: format!("{text} ({why})"), touched: true }
    };
    p.set(Phase::Disk, 0.1);
    let image = image(&w.media).ok_or_else(|| before("A imagem do DarkOS não está na mídia. Grave o pendrive de novo."))?;
    if let Some(why) = w.layout.trouble(&w.disk) {
        return Err(before(why));
    }
    // a stick that was put in or taken out changes the numbers of the disks
    if !pc::disk_now(w.disk.n).is_some_and(|now| w.disk.same(&now)) || pc::disk_of(w.media.to_string_lossy().chars().next().unwrap_or('X')) == Some(w.disk.n) {
        return Err(before("Os discos mudaram desde que você escolheu. Confira e escolha de novo."));
    }
    let free = pc::free_letters();
    let [system, boot, recovery, ..] = free[..] else { return Err(before("Faltam letras de unidade. Tire os outros pendrives e tente de novo.")) };
    let l = Letters { boot, system, recovery };

    if let Err(e) = diskpart(&w.layout.script(&w.disk, l)) {
        // the first thing asked may be the room of another partition, which Windows can refuse with nothing changed
        if pc::disk_now(w.disk.n).is_some_and(|now| w.disk.same(&now)) {
            return Err(before("O Windows não deixou mudar as partições deste disco. Nada foi apagado. Escolha outro tamanho ou outro espaço."));
        }
        return Err(after("O particionamento parou no meio.", e));
    }
    let root = PathBuf::from(format!("{system}:\\"));
    let win = root.join("Windows");

    p.set(Phase::Check, 0.0);
    apply(&image, &root, p).map_err(|e| after("A cópia do sistema parou. O pendrive ou o disco pode estar com defeito.", e))?;

    p.set(Phase::Drivers, 0.0);
    let more = w.media.join(r"sources\$OEM$\$1");
    if more.is_dir() && let Err(e) = extras(&more, &root) {
        log(&format!("extras: {e}"));
    }
    for d in &w.drivers {
        // one that Windows does not take is not worth losing the installation
        let _ = run("dism.exe", &["/English", &format!("/Image:{}", root.display()), "/Add-Driver", &format!("/Driver:{}", d.display()), "/Recurse"]);
    }

    p.set(Phase::Boot, 0.0);
    let firmware = if w.layout.bios { "BIOS" } else { "UEFI" };
    let win_text = win.to_string_lossy().into_owned();
    run("bcdboot.exe", &[&win_text, "/s", &format!("{boot}:"), "/f", firmware]).map_err(|e| after("Não deu para gravar a inicialização.", e))?;
    if w.layout.bios {
        run("bootsect.exe", &["/nt60", &format!("{boot}:"), "/mbr"]).or_else(|_| run(w.media.join("boot").join("bootsect.exe"), &["/nt60", &format!("{boot}:"), "/mbr"])).map_err(|e| after("Não deu para gravar a inicialização.", e))?;
    }
    // its name in the menu, when there is another system
    let store = format!("{boot}:\\{}\\BCD", if w.layout.bios { "Boot" } else { r"EFI\Microsoft\Boot" });
    let _ = run(win.join(r"System32\bcdedit.exe"), &["/store", &store, "/set", "{default}", "description", "DarkOS"]);
    p.set(Phase::Boot, 0.5);
    if let Err(e) = rescue(&win, recovery) {
        log(&format!("recovery: {e}")); // DarkOS starts without it, and Windows makes it again
    }
    let _ = diskpart(&w.layout.hide_recovery(l));

    p.set(Phase::Finish, 0.0);
    let covered = answers(w, &root).map_err(|e| after("Não deu para preparar a primeira entrada.", e))?;
    if covered && let Err(e) = quiet_logon(&win) {
        log(&format!("logon: {e}"));
    }
    let _ = std::fs::copy(log_file(), root.join("ProgramData/DarkOS/Logs/DarkOS-Setup.log"));
    p.set(Phase::Finish, 1.0);
    Ok(())
}

fn bytes_read(process: isize) -> u64 {
    use windows::Win32::{Foundation::HANDLE, System::Threading::{GetProcessIoCounters, IO_COUNTERS}};
    let mut n = IO_COUNTERS::default();
    let _ = unsafe { GetProcessIoCounters(HANDLE(process as *mut _), &mut n) };
    n.ReadTransferCount
}

/// DISM with its percentage.
fn apply(image: &Path, to: &Path, p: &Progress) -> Done {
    let args = ["/English", "/Apply-Image", &format!("/ImageFile:{}", image.display()), "/Index:1", &format!("/ApplyDir:{}", to.display()), "/CheckIntegrity"];
    log(&format!("> dism {}", args.join(" ")));
    let mut c = command("dism.exe", &args).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
    let (mut line, mut buf) = (String::new(), [0u8; 512]);
    let size = std::fs::metadata(image).map_or(0, |m| m.len()).max(1);
    let (process, copying) = (c.as_raw_handle() as isize, AtomicBool::new(false));
    if let Some(mut out) = c.stdout.take() {
        std::thread::scope(|s| {
            // it says nothing while it checks: what it has read of the image tells how far it is
            s.spawn(|| {
                while !copying.load(Relaxed) {
                    p.set(Phase::Check, (bytes_read(process) as f64 / size as f64) as f32);
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
            });
            while let Ok(n) = out.read(&mut buf) {
                if n == 0 {
                    break;
                }
                line += &String::from_utf8_lossy(&buf[..n]);
                if let Some(x) = percent(&line) {
                    copying.store(true, Relaxed);
                    p.set(Phase::Copy, x / 100.0);
                }
                let mut from = line.len().saturating_sub(400);
                while !line.is_char_boundary(from) {
                    from -= 1;
                }
                line.drain(..from);
            }
            copying.store(true, Relaxed);
        });
    }
    let s = c.wait().map_err(|e| e.to_string())?;
    log(&format!("{}\n= {:?}", line.trim(), s.code()));
    if s.success() { Ok(()) } else { Err(format!("dism {}", s.code().unwrap_or(-1))) }
}
/// The last `45.0%` of it.
fn percent(s: &str) -> Option<f32> {
    let end = s.rfind('%')?;
    let from = s[..end].rfind(|c: char| !c.is_ascii_digit() && c != '.').map_or(0, |i| i + 1);
    s[from..end].parse().ok()
}

/// Windows RE in its own partition, where updates expect it.
fn rescue(win: &Path, letter: char) -> Done {
    let file = win.join("System32/Recovery/Winre.wim");
    let dir = PathBuf::from(format!("{letter}:\\Recovery\\WindowsRE"));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let _ = run("attrib.exe", &["-h", "-s", &file.to_string_lossy()]);
    std::fs::copy(&file, dir.join("Winre.wim")).map_err(|e| format!("Winre.wim: {e}"))?;
    run(win.join("System32/Reagentc.exe"), &["/setreimage", "/path", &dir.to_string_lossy(), "/target", &win.to_string_lossy()])?;
    let _ = std::fs::remove_file(&file);
    Ok(())
}

/// What the media has over the image, in the folder that the installer of Windows copies too. A file that fails stays as it
/// was in the image: each one is written beside its place and takes it whole.
fn extras(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for f in std::fs::read_dir(from)? {
        let f = f?;
        let (src, dst) = (f.path(), to.join(f.file_name()));
        if f.file_type()?.is_dir() {
            extras(&src, &dst)?;
            continue;
        }
        let mut new = dst.clone().into_os_string();
        new.push(".new");
        // the files the image got from a disc are still read-only, and those are not replaced
        if let Ok(m) = std::fs::metadata(&dst) && m.permissions().readonly() {
            let mut p = m.permissions();
            #[allow(clippy::permissions_set_readonly_false)] // Windows: only the attribute
            p.set_readonly(false);
            let _ = std::fs::set_permissions(&dst, p);
        }
        // not a copy: what is on a disc is read-only
        if let Err(e) = std::fs::read(&src).and_then(|b| std::fs::write(&new, b)).and_then(|()| std::fs::rename(&new, &dst)) {
            log(&format!("! {}: {e}", dst.display()));
            let _ = std::fs::remove_file(&new);
        }
    }
    Ok(())
}

pub const COVER: &str = r"C:\ProgramData\DarkOS\Setup\DarkOS-Setup.exe --welcome";
/// The answer file of the media, with the first command of the first logon being this program: it covers the desktop while
/// that is not ready.
fn with_cover(xml: &str) -> Option<String> {
    // the comments of the file name the script too
    let (from, to) = xml.match_indices("<CommandLine>").find_map(|(i, tag)| {
        let from = i + tag.len();
        let to = from + xml[from..].find("</CommandLine>")?;
        xml[from..to].contains("First-Logon.ps1").then_some((from, to))
    })?;
    Some(format!("{}{COVER}{}", &xml[..from], &xml[to..]))
}
/// Gives whether the cover will be there.
fn answers(w: &Work, root: &Path) -> Done<bool> {
    let e = |e: std::io::Error| e.to_string();
    let mut xml = std::fs::read_to_string(w.media.join("autounattend.xml")).map_err(e)?;
    let dir = root.join("ProgramData/DarkOS/Setup");
    let copied = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join("DarkOS-Setup.exe"), std::fs::read(std::env::current_exe()?)?)); // not a copy: what is on a disc is read-only
    let covered = match (copied, with_cover(&xml)) {
        (Ok(_), Some(x)) => {
            xml = x;
            true
        }
        (r, x) => {
            log(&format!("! no cover: {r:?}, {}", x.is_some()));
            false
        }
    };
    let panther = root.join("Windows/Panther");
    // the answers of the machine where the image was made would come first
    let _ = std::fs::remove_dir_all(panther.join("Unattend"));
    std::fs::create_dir_all(&panther).map_err(e)?;
    std::fs::write(panther.join("unattend.xml"), xml).map_err(e)?;
    Ok(covered)
}

const POLICY: &str = r"Microsoft\Windows\CurrentVersion\Policies\System";
const LOCK: &str = r"Microsoft\Windows\CurrentVersion\PersonalizationCSP";
const LOCK_IMAGE: &str = r"C:\ProgramData\DarkOS\Branding\lockscreen.jpg";
/// Without the blue pages that say hello, and with the picture of DarkOS behind the first logon: the cover is there instead.
/// It takes the picture back, since that would keep the person from changing it. The pages are off in DarkOS anyway.
fn quiet_logon(win: &Path) -> Done {
    const HIVE: &str = r"HKLM\DARKOS_NEW";
    run("reg.exe", &["load", HIVE, &win.join("System32/config/SOFTWARE").to_string_lossy()])?;
    let r = run("reg.exe", &["add", &format!(r"{HIVE}\{POLICY}"), "/v", "EnableFirstLogonAnimation", "/t", "REG_DWORD", "/d", "0", "/f"]);
    if win.with_file_name("ProgramData").join(r"DarkOS\Branding\lockscreen.jpg").is_file() {
        for (name, kind, value) in [("LockScreenImagePath", "REG_SZ", LOCK_IMAGE), ("LockScreenImageUrl", "REG_SZ", LOCK_IMAGE), ("LockScreenImageStatus", "REG_DWORD", "1")] {
            let _ = run("reg.exe", &["add", &format!(r"{HIVE}\{LOCK}"), "/v", name, "/t", kind, "/d", value, "/f"]);
        }
    }
    run("reg.exe", &["unload", HIVE])?;
    r.map(|_| ())
}

/// In the new system, before its own theme comes: with these there, the picture could not be changed.
pub fn free_lock_screen() {
    for name in ["LockScreenImagePath", "LockScreenImageUrl", "LockScreenImageStatus"] {
        let _ = run("reg.exe", &["delete", &format!(r"HKLM\SOFTWARE\{LOCK}"), "/v", name, "/f"]);
    }
}

/// In the new system, once the desktop is there.
pub fn tidy() {
    // this file is in use: a command that waits for its end deletes it
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)).filter(|d| d.ends_with(r"DarkOS\Setup")) {
        let line = format!("ping -n 4 127.0.0.1 >nul & rd /s /q \"{}\"", dir.display());
        let _ = Command::new("cmd.exe").raw_arg("/c").raw_arg(line).current_dir("C:\\").creation_flags(HIDDEN).spawn();
    }
}

pub fn restart(off: bool) {
    log("bye");
    let _ = run("wpeutil.exe", &[if off { "shutdown" } else { "reboot" }]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_programs_of_windows_say() {
        assert_eq!(percent("[==    4.0%   ]\r[===========23.7%      "), Some(23.7));
        assert_eq!(percent("Applying image"), None);
        assert_eq!(megabytes("O número máximo de bytes recuperáveis é:  207 GB (212234 MB)\r\n"), Some(212_234));
        assert_eq!(megabytes("The maximum number of reclaimable bytes is:  512 MB\r\n"), Some(512));
        assert_eq!(megabytes("Erro"), None);
    }

    #[test]
    fn the_bar_only_goes_forward() {
        let (p, mut last) = (Progress::default(), -1.0);
        for (phase, _) in STEPS {
            for part in [0.0, 0.5, 1.0] {
                p.set(phase, part);
                assert!(p.all() >= last && p.phase() == phase);
                last = p.all();
            }
        }
        assert_eq!(last, 1.0);
    }

    #[test]
    fn the_files_of_the_media_go_over_the_image() {
        let dir = std::env::temp_dir().join(format!("darkos-extras-{}", std::process::id()));
        let (from, to) = (dir.join("from"), dir.join("to"));
        for d in [from.join("a/b"), to.join("a/b")] {
            std::fs::create_dir_all(d).unwrap();
        }
        for (f, text) in [(from.join("a/b/old.txt"), "new"), (from.join("a/more.txt"), "more"), (to.join("a/b/old.txt"), "old"), (to.join("a/b/stays.txt"), "stays")] {
            std::fs::write(f, text).unwrap();
        }
        let mut p = std::fs::metadata(to.join("a/b/old.txt")).unwrap().permissions();
        p.set_readonly(true);
        std::fs::set_permissions(to.join("a/b/old.txt"), p).unwrap();
        extras(&from, &to).unwrap();
        let now: Vec<_> = ["a/b/old.txt", "a/more.txt", "a/b/stays.txt"].iter().map(|f| std::fs::read_to_string(to.join(f)).unwrap()).collect();
        assert_eq!(now, ["new", "more", "stays"]);
        assert_eq!(std::fs::read_dir(to.join("a/b")).unwrap().count(), 2, "nothing is left beside them");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_cover_takes_the_place_of_the_script() {
        let xml = "<a><!-- First-Logon.ps1 --><CommandLine>x.exe</CommandLine><CommandLine>powershell.exe -File C:\\P\\First-Logon.ps1</CommandLine></a>";
        assert_eq!(with_cover(xml).unwrap(), format!("<a><!-- First-Logon.ps1 --><CommandLine>x.exe</CommandLine><CommandLine>{COVER}</CommandLine></a>"));
        assert_eq!(with_cover("<a/>"), None);
    }
}
