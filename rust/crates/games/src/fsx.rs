//! Shared by the game tools: errors in both languages, integrity of shipped programs, PE files, signatures, processes.
use dh_core::i18n::I18n;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::Security::Cryptography::{CERT_NAME_ATTR_TYPE, CertGetNameStringW};
use windows::Win32::Security::WinTrust::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Threading::*;
use windows::core::{HSTRING, PCWSTR, PWSTR};

/// An error raised away from the screen: its two texts travel together and the screen picks one.
#[derive(Debug, Clone, PartialEq)]
pub struct Fail {
    pub pt: &'static str,
    pub en: &'static str,
    pub detail: String,
}
pub type Res<T> = Result<T, Fail>;

pub fn fail(pt: &'static str, en: &'static str) -> Fail {
    Fail { pt, en, detail: String::new() }
}
impl Fail {
    pub fn with(mut self, d: impl std::fmt::Display) -> Self {
        self.detail = d.to_string();
        self
    }
    pub fn text(&self, t: &I18n) -> String {
        let s = t.tx(self.pt, self.en);
        let d = network(&self.detail).map_or(self.detail.as_str(), |(pt, en)| t.tx(pt, en));
        if d.is_empty() { s.into() } else if s.is_empty() { d.into() } else { format!("{s} {d}") }
    }
}
/// The network errors people meet, in words.
fn network(e: &str) -> Option<(&'static str, &'static str)> {
    let l = e.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|x| l.contains(x));
    Some(if has(&["lookup address", "host not found", "dns", "os error 11001"]) {
        ("sem conexão com a internet, ou o DNS não respondeu.", "no internet connection, or DNS did not answer.")
    } else if l.starts_with("timeout") || has(&["os error 10060"]) {
        ("o servidor demorou demais para responder.", "the server took too long to answer.")
    } else if has(&["os error 10061", "os error 10054", "os error 10051", "connection refused", "connection reset", "peer disconnected"]) {
        ("a conexão foi recusada ou caiu.", "the connection was refused or dropped.")
    } else if has(&["http status: 403", "http status: 429"]) {
        ("o servidor pediu para esperar. Tente de novo mais tarde.", "the server asked to wait. Try again later.")
    } else if has(&["http status: 404"]) {
        ("o arquivo não está mais no servidor.", "the file is no longer on the server.")
    } else if has(&["http status: 5"]) {
        ("o servidor está com problema. Tente de novo mais tarde.", "the server has a problem. Try again later.")
    } else {
        return None;
    })
}
impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Self {
        match e.raw_os_error() {
            Some(32 | 33) => fail("Arquivo em uso. Feche o jogo e tente de novo.", "File in use. Close the game and try again."),
            Some(5) => fail("O Windows negou o acesso a este arquivo ou pasta.", "Windows denied access to this file or folder."),
            // from 10000 on they are of the network
            Some(1..10_000) => fail("Não deu para ler ou gravar um arquivo.", "A file could not be read or written.").with(e),
            _ => fail("", "").with(e),
        }
    }
}
impl From<String> for Fail {
    fn from(e: String) -> Self {
        fail("", "").with(e)
    }
}
impl From<windows::core::Error> for Fail {
    fn from(e: windows::core::Error) -> Self {
        fail("", "").with(e)
    }
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Local date and time the way the language writes it.
pub fn when(t: &I18n, ms: i64) -> String {
    use chrono::TimeZone;
    match chrono::Local.timestamp_millis_opt(ms).single() {
        Some(d) if ms > 0 => d.format(t.tx("%d/%m/%Y %H:%M", "%Y-%m-%d %H:%M")).to_string(),
        _ => "--".into(),
    }
}

pub fn stamp() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
}

/// Lower-case path for comparisons.
pub fn key(p: impl AsRef<Path>) -> String {
    p.as_ref().to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// `child` is strictly below `parent` and does not climb out of it.
pub fn inside(child: &Path, parent: &Path) -> bool {
    use std::path::Component::*;
    let (c, p) = (key(child), key(parent));
    !p.is_empty() && !child.components().any(|x| matches!(x, ParentDir | CurDir)) && child.is_absolute() && c.len() > p.len() + 1 && c.starts_with(&p) && c.as_bytes()[p.len()] == b'\\'
}

/// A link or junction: never walked into. Files of OneDrive carry the same attribute as links but are the real thing.
pub fn is_link(m: &std::fs::Metadata) -> bool {
    m.file_type().is_symlink()
}

pub fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let m = e.metadata()?;
        if is_link(&m) {
            continue;
        }
        let d = to.join(e.file_name());
        if m.is_dir() { copy_tree(&e.path(), &d)? } else { place(&e.path(), &d)? }
    }
    Ok(())
}

/// What a file is called while it is being written beside the one it takes the place of.
pub const HALF: &str = ".darkhub-new";
/// Puts a copy of `from` where `to` is, whole or not at all: it is written beside it and only then takes its name.
pub fn place(from: &Path, to: &Path) -> std::io::Result<()> {
    let half = to.with_added_extension(&HALF[1..]);
    writable(&half); // left by a time that was cut
    #[cfg(test)]
    if cut::due() {
        let b = std::fs::read(from)?;
        std::fs::write(&half, &b[..b.len() / 2])?;
        cut::now();
    }
    let done = (|| {
        std::fs::copy(from, &half)?;
        let was = writable(&half);
        // a power cut after the rename must not leave an empty file
        std::fs::File::options().write(true).open(&half)?.sync_all()?;
        locked(&half, was);
        step();
        over(&half, to)
    })();
    if done.is_err() {
        writable(&half);
        let _ = std::fs::remove_file(&half);
    }
    done
}
/// Copies over a file that stays the same one: it keeps who may open it, which a new one in its place would not.
/// Whoever calls it has a copy of what was there.
pub fn pour(from: &Path, to: &Path) -> std::io::Result<()> {
    let was = writable(to);
    #[cfg(test)]
    if cut::due() {
        let b = std::fs::read(from)?;
        std::fs::write(to, &b[..b.len() / 2])?;
        cut::now();
    }
    std::fs::copy(from, to).map(|_| ()).inspect_err(|_| locked(to, was))
}
/// Renames `from` over `to`, also when `to` is read-only.
pub fn over(from: &Path, to: &Path) -> std::io::Result<()> {
    let was = writable(to);
    std::fs::rename(from, to).inspect_err(|_| locked(to, was))
}
fn marks(f: &Path, to: u32) -> bool {
    use windows::Win32::Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, SetFileAttributesW};
    // the path as it is told to the rest of Windows, also a very long one
    let f = std::path::absolute(f).unwrap_or_else(|_| f.into());
    let long = f.as_os_str().len() > 240 && f.to_string_lossy().as_bytes().get(1) == Some(&b':');
    let f = if long { HSTRING::from(format!(r"\\?\{}", f.display())) } else { HSTRING::from(&*f) };
    unsafe { SetFileAttributesW(&f, FILE_FLAGS_AND_ATTRIBUTES(to)) }.is_ok()
}
/// Some games write their files read-only or hidden, and then nothing is copied over them. Takes these marks off, and says
/// which ones the file had.
pub fn writable(f: &Path) -> Option<u32> {
    use std::os::windows::fs::MetadataExt;
    const MARKS: u32 = 1 | 2 | 4; // read-only, hidden, of the system
    const NORMAL: u32 = 128; // zero would change nothing
    let was = std::fs::metadata(f).ok().filter(std::fs::Metadata::is_file)?.file_attributes();
    let free = was & !MARKS;
    (free != was && marks(f, if free == 0 { NORMAL } else { free })).then_some(was)
}
/// Puts back what `writable` took off.
fn locked(f: &Path, was: Option<u32>) {
    if let Some(w) = was {
        marks(f, w);
    }
}
/// Deletes a file or a folder, read-only files too. What is not there is no error.
pub fn wipe(p: &Path) -> std::io::Result<()> {
    fn free(d: &Path) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            match e.metadata() {
                Ok(m) if is_link(&m) => {}
                Ok(m) if m.is_dir() => free(&e.path()),
                _ => _ = writable(&e.path()),
            }
        }
    }
    let Ok(m) = std::fs::symlink_metadata(p) else { return Ok(()) };
    let r = if m.is_dir() {
        std::fs::remove_dir_all(p).or_else(|_| {
            free(p);
            std::fs::remove_dir_all(p)
        })
    } else {
        std::fs::remove_file(p).or_else(|e| match writable(p) {
            None => Err(e),
            was => std::fs::remove_file(p).inspect_err(|_| locked(p, was)),
        })
    };
    match r {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}
/// Takes out of a folder what a `place` that was cut left there.
pub fn sweep(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(HALF)) {
        let _ = wipe(&e.path());
    }
}
/// Where the program could die between two changes. Only the tests make it so.
pub fn step() {
    #[cfg(test)]
    if cut::due() {
        cut::now();
    }
}
/// The PC goes off in the middle of something: the thread of a test ends there, and nothing of it is tidied up.
#[cfg(test)]
pub mod cut {
    use std::cell::Cell;
    thread_local!(static LEFT: Cell<Option<usize>> = const { Cell::new(None) });
    pub fn due() -> bool {
        LEFT.with(|l| {
            let n = l.get();
            l.set(n.and_then(|n| n.checked_sub(1)));
            n == Some(0)
        })
    }
    pub fn now() -> ! {
        std::panic::resume_unwind(Box::new("off"))
    }
    /// Does `f` until its step `n`. False: it has fewer steps, and went to the end.
    pub fn at<T>(n: usize, f: impl FnOnce() -> T) -> bool {
        LEFT.with(|l| l.set(Some(n)));
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
        LEFT.with(|l| l.set(None));
        r.is_err_and(|e| if e.downcast_ref() == Some(&"off") { true } else { std::panic::resume_unwind(e) })
    }
}

/// Shipped helper checked against integrity.json. An installed app refuses a changed file; a source checkout, where the
/// helpers are rebuilt often, does not.
pub fn shipped(names: &[&str]) -> Res<PathBuf> {
    let missing = || fail("Um arquivo do DarkHub não veio nesta instalação:", "A DarkHub file is missing from this installation:");
    let list = dh_core::sys::bundled("electron/services/integrity.json").ok_or_else(|| missing().with("integrity.json"))?;
    let dir = list.parent().expect("a file has a folder").to_path_buf();
    let m: serde_json::Value = serde_json::from_slice(&std::fs::read(&list)?).map_err(|e| missing().with(e))?;
    let installed = std::env::current_exe().is_ok_and(|e| e.parent().is_some_and(|p| dir.starts_with(p)));
    for n in names {
        let f = dir.join(n.replace('/', "\\"));
        if !f.is_file() {
            return Err(missing().with(n));
        }
        if installed && m["files"][*n].as_str() != Some(&dh_core::web::sha256_file(&f)?) {
            return Err(fail("Arquivo do DarkHub alterado ou corrompido. Reinstale o DarkHub.", "A DarkHub file was changed or is corrupted. Reinstall DarkHub.").with(n));
        }
    }
    Ok(dir.join(names[0].replace('/', "\\")))
}

/// Machine type of a PE file: 0x8664 is 64-bit x86.
pub fn pe_machine(file: &Path) -> std::io::Result<Option<u16>> {
    let mut b = Vec::new();
    std::fs::File::open(file)?.take(4096).read_to_end(&mut b)?;
    Ok((|| {
        if b.get(..2)? != b"MZ" {
            return None;
        }
        let at = u32::from_le_bytes(b.get(0x3c..0x40)?.try_into().ok()?) as usize;
        if b.get(at..at.checked_add(4)?)? != b"PE\0\0" {
            return None;
        }
        Some(u16::from_le_bytes(b.get(at + 4..at + 6)?.try_into().ok()?))
    })())
}
pub fn is_x64(file: &Path) -> bool {
    matches!(pe_machine(file), Ok(Some(0x8664)))
}
/// Of a program: false only when it is known to be of another kind. Windows lets nobody read those of some Xbox games.
pub fn maybe_x64(program: &Path) -> bool {
    !pe_machine(program).is_ok_and(|m| m != Some(0x8664))
}

fn version_in(b: &[u8]) -> Option<String> {
    let n = |i: usize| b.get(i..i + 4).map(|x| u32::from_le_bytes(x.try_into().expect("4 bytes")));
    let mut from = 0;
    while let Some(i) = b.get(from..)?.windows(4).position(|w| w == [0xbd, 0x04, 0xef, 0xfe]) {
        let at = from + i;
        if n(at + 4) == Some(0x0001_0000) {
            let (ms, ls) = (n(at + 8)?, n(at + 12)?);
            return Some(format!("{}.{}.{}.{}", ms >> 16, ms & 0xffff, ls >> 16, ls & 0xffff));
        }
        from = at + 4;
    }
    None
}

/// File version from the PE's fixed version block (last 4 MB first: resources are normally at the end).
pub fn file_version(file: &Path) -> Option<String> {
    let mut f = std::fs::File::open(file).ok()?;
    let size = f.metadata().ok()?.len();
    let tail = 4 << 20;
    f.seek(SeekFrom::Start(size.saturating_sub(tail))).ok()?;
    let mut b = Vec::new();
    (&mut f).take(tail).read_to_end(&mut b).ok()?;
    version_in(&b).or_else(|| if size > tail { version_in(&std::fs::read(file).ok()?) } else { None })
}

/// Dotted versions compared as numbers.
pub fn older(a: &str, b: &str) -> bool {
    let p = |s: &str| s.split('.').map(|x| x.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    let (mut a, mut b) = (p(a), p(b));
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    a < b
}

/// Organisation in the certificate of a file whose Authenticode signature Windows accepts; None when it does not.
pub fn signer(file: &Path) -> Option<String> {
    let name = HSTRING::from(file.as_os_str());
    let mut info = WINTRUST_FILE_INFO { cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32, pcwszFilePath: PCWSTR(name.as_ptr()), ..Default::default() };
    let mut d = WINTRUST_DATA { cbStruct: size_of::<WINTRUST_DATA>() as u32, dwUIChoice: WTD_UI_NONE, dwUnionChoice: WTD_CHOICE_FILE, dwStateAction: WTD_STATEACTION_VERIFY, ..Default::default() };
    d.Anonymous.pFile = &mut info;
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    unsafe {
        let ok = WinVerifyTrust(HWND::default(), &mut action, (&raw mut d).cast()) == 0;
        let org = (|| {
            let p = WTHelperProvDataFromStateData(d.hWVTStateData);
            if !ok || p.is_null() {
                return None;
            }
            let s = WTHelperGetProvSignerFromChain(p, 0, false, 0);
            if s.is_null() || (*s).csCertChain == 0 {
                return None;
            }
            let cert = (*(*s).pasCertChain).pCert;
            let mut b = [0u16; 256];
            let n = CertGetNameStringW(cert, CERT_NAME_ATTR_TYPE, 0, Some(c"2.5.4.10".as_ptr().cast()), Some(&mut b)) as usize;
            (n > 1).then(|| String::from_utf16_lossy(&b[..n - 1]))
        })();
        d.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(HWND::default(), &mut action, (&raw mut d).cast());
        org
    }
}

pub struct Handle(pub HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub fn wide(b: &[u16]) -> String {
    String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())])
}

/// Every process: id, parent id and program name.
pub fn processes() -> Vec<(u32, u32, String)> {
    let mut v = vec![];
    unsafe {
        let Ok(h) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return v };
        let h = Handle(h);
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(h.0, &mut e).is_ok();
        while ok {
            v.push((e.th32ProcessID, e.th32ParentProcessID, wide(&e.szExeFile)));
            ok = Process32NextW(h.0, &mut e).is_ok();
        }
    }
    v
}

pub fn process_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let h = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(&b[..n as usize])))
    }
}

/// Name of a program running from this folder, if any: files in use must not be swapped.
pub fn running_in(dir: &Path) -> Option<String> {
    processes().into_iter().find(|(pid, _, _)| process_path(*pid).is_some_and(|p| inside(&p, dir))).map(|p| p.2)
}

pub fn close_game(dir: &Path) -> Res<()> {
    match running_in(dir) {
        Some(n) => Err(fail("Feche o jogo antes. Está aberto:", "Close the game first. Still open:").with(n)),
        None => Ok(()),
    }
}

/// Folders an anti-cheat lives in.
pub fn anticheat_dir(name: &str) -> bool {
    let n = name.to_lowercase();
    ["easyanticheat", "easyanticheat_eos", "battleye", "eac", "vanguard", "xigncode", "xigncode3", "nprotect", "gameguard", "anticheatexpert", "ricochet", "faceit", "punkbuster", "equ8"].contains(&n.as_str()) || n.contains("anticheat") || n.contains("anti-cheat")
}

/// `*`: any ending. The limiter has the same list.
const AC_FILES: [&str; 6] = ["start_protected_game.exe", "easyanticheat*", "eaanticheat*", "randgrid.sys", "mhyprot*", "hoyokprotect.sys"];
/// Files of an anti-cheat that sit beside the game, with no folder of their own: Easy Anti-Cheat, EA's, Call of Duty's and HoYoverse's.
fn anticheat_file(name: &str) -> bool {
    let n = name.to_lowercase();
    AC_FILES.iter().any(|f| f.strip_suffix('*').map_or(n == *f, |f| n.starts_with(f)))
}

/// Folders that hold many games or programs: what is beside them says nothing about one game.
pub fn shelf(p: &Path) -> bool {
    let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    n.is_empty() || n.starts_with("program files") || n.contains("library") || ["common", "steamapps", "epic games", "gog games", "gog galaxy", "xboxgames", "games", "jogos", "users", "desktop", "downloads", "documents", "temp"].contains(&n.as_str()) || p.join("steamapps").is_dir()
}
/// Games on Valve's own anti-cheat (VAC), which leaves no file of its own in the folder.
const VAC: [&str; 9] = ["counter-strike global offensive", "counter-strike 2", "dota 2 beta", "team fortress 2", "left 4 dead 2", "left 4 dead", "counter-strike source", "half-life", "half-life 2 deathmatch"];

/// First anti-cheat found near the game: its own folder tree, and what sits beside each folder up to the game's top one.
pub fn anticheat_near(dir: &Path) -> Option<String> {
    fn look(dir: &Path, depth: u8, left: &mut u32) -> Option<String> {
        let mut sub = vec![];
        for e in std::fs::read_dir(dir).ok()?.flatten() {
            *left = left.checked_sub(1)?;
            let (Ok(m), n) = (e.metadata(), e.file_name().to_string_lossy().into_owned()) else { continue };
            if m.is_dir() && !is_link(&m) {
                if anticheat_dir(&n) {
                    return Some(n);
                }
                sub.push(e.path());
            } else if anticheat_file(&n) {
                return Some(n);
            }
        }
        if depth == 0 { None } else { sub.iter().find_map(|s| look(s, depth - 1, left)) }
    }
    if crate::discover::of_riot(dir) {
        return Some("Riot Vanguard".into());
    }
    let mut left = 20_000;
    let up = dir.ancestors().find(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("binaries"))).and_then(|b| b.parent()?.parent());
    look(dir, 3, &mut left).or_else(|| look(up?, 2, &mut left)).or_else(|| {
        dir.ancestors().take(6).take_while(|p| !shelf(p)).find_map(|p| {
            let n = p.file_name()?.to_string_lossy().to_lowercase();
            if VAC.contains(&n.as_str()) { Some("VAC".into()) } else { look(p, 0, &mut left) }
        })
    })
}

/// Unpacks a zip or 7z with the bsdtar that comes with Windows, which refuses paths that leave the target folder.
pub fn unpack(archive: &Path, to: &Path) -> Res<()> {
    std::fs::create_dir_all(to)?;
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let mut c = dh_core::proc::hidden(format!(r"{root}\System32\tar.exe"));
    c.arg("-xf").arg(archive).arg("-C").arg(to);
    dh_core::proc::output(c, std::time::Duration::from_secs(300)).map_err(|e| fail("Não foi possível descompactar o pacote:", "Could not unpack the package:").with(e.trim()))?;
    Ok(())
}

/// Latest (or tagged) GitHub release file that matches, with the SHA-256 GitHub publishes. Without one there is nothing to
/// check the download against, so it is refused.
pub struct Asset {
    pub tag: String,
    pub name: String,
    pub url: String,
    pub sha256: String,
    pub page: String,
}
pub fn release(api: &str, wanted: impl Fn(&str) -> bool) -> Res<Asset> {
    asset(&github(api)?, wanted)
}
pub fn github(api: &str) -> Res<serde_json::Value> {
    dh_core::web::get_json(api).map_err(|e| if e.ends_with("403") || e.ends_with("429") {
        fail("O GitHub limita as consultas por hora de cada rede, e o limite desta acabou. Tente de novo mais tarde.", "GitHub limits the requests per hour of each network, and this one ran out. Try again later.")
    } else {
        fail("O GitHub não respondeu:", "GitHub did not answer:").with(e)
    })
}
pub fn asset(v: &serde_json::Value, wanted: impl Fn(&str) -> bool) -> Res<Asset> {
    let s = |v: &serde_json::Value| v.as_str().unwrap_or("").to_string();
    let a = v["assets"].as_array().and_then(|l| l.iter().find(|a| wanted(a["name"].as_str().unwrap_or("")))).ok_or_else(|| fail("A versão publicada não tem o pacote esperado.", "The published release does not have the expected package."))?;
    let sha256 = s(&a["digest"]).strip_prefix("sha256:").filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())).map(String::from).ok_or_else(|| fail("O autor não publicou o SHA-256 do arquivo; download recusado.", "The author did not publish the file's SHA-256; download refused."))?;
    let url = s(&a["browser_download_url"]);
    if !url.starts_with("https://github.com/") {
        return Err(fail("Endereço de download inesperado.", "Unexpected download address."));
    }
    Ok(Asset { tag: s(&v["tag_name"]), name: s(&a["name"]), url, sha256, page: s(&v["html_url"]) })
}

#[cfg(test)]
pub fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("dh-games-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
/// Removes the folder of a test that drew a page: another thread may still have a program in it open, to read its icon.
#[cfg(test)]
pub fn done_with(d: PathBuf) {
    for _ in 0..100 {
        if std::fs::remove_dir_all(&d).is_ok() || !d.exists() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    std::fs::remove_dir_all(d).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    #[test]
    fn windows_files_are_read_right() {
        let me = std::env::current_exe().unwrap();
        assert!(is_x64(&me) && maybe_x64(&me));
        assert!(!maybe_x64(Path::new(r"C:\Windows\SysWOW64\where.exe")) && maybe_x64(Path::new(r"C:\nowhere.exe")));
        assert_eq!(signer(&me), None);
        // explorer.exe carries an embedded signature
        assert!(signer(Path::new(r"C:\Windows\explorer.exe")).unwrap().contains("Microsoft"));
        assert!(file_version(Path::new(r"C:\Windows\explorer.exe")).unwrap().starts_with("10.0."));
        assert_eq!(pe_machine(Path::new(r"C:\Windows\win.ini")).unwrap(), None);
    }
    #[test]
    fn version_and_containment() {
        assert!(older("3.7.10", "3.10") && !older("310.2.1.0", "310.2.1") && older("1", "1.0.1"));
        let p = Path::new(r"C:\Games\X");
        assert!(inside(Path::new(r"c:\games\x\a.dll"), p));
        // a folder that is not known holds nothing, also when the file is on the network
        assert!(!inside(Path::new(r"\\server\saves\a"), Path::new("")));
        assert!(!inside(Path::new(r"C:\Games\X"), p) && !inside(Path::new(r"C:\Games\XY\a"), p) && !inside(Path::new(r"C:\Games\X\..\Y"), p) && !inside(Path::new("a"), p));
    }
    #[test]
    fn own_process_is_listed() {
        let me = std::env::current_exe().unwrap();
        assert!(processes().iter().any(|p| p.0 == std::process::id()));
        assert_eq!(process_path(std::process::id()).map(key), Some(key(&me)));
        assert!(running_in(me.parent().unwrap()).is_some());
    }
    #[test]
    fn anticheat_is_found_from_the_binaries_folder() {
        let d = temp("ac");
        let bin = d.join(r"Game\Binaries\Win64");
        std::fs::create_dir_all(&bin).unwrap();
        assert_eq!(anticheat_near(&bin), None);
        std::fs::create_dir_all(d.join("EasyAntiCheat")).unwrap();
        assert_eq!(anticheat_near(&bin).as_deref(), Some("EasyAntiCheat"));
        // any other layout, but never past the folder that holds all the games
        let deep = d.join(r"common\One\bin\x64");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::create_dir_all(d.join(r"common\BattlEye")).unwrap();
        assert_eq!(anticheat_near(&deep), None);
        std::fs::create_dir_all(d.join(r"common\One\BattlEye")).unwrap();
        assert_eq!(anticheat_near(&deep).as_deref(), Some("BattlEye"));
        let vac = d.join(r"common\dota 2 beta\game\bin\win64");
        std::fs::create_dir_all(&vac).unwrap();
        assert_eq!(anticheat_near(&vac).as_deref(), Some("VAC"));
        for f in ["EAAntiCheat.GameServiceLauncher.exe", "randgrid.sys", "mhyprot3.sys", "HoYoKProtect.sys"] {
            let game = d.join("common").join(f.replace('.', ""));
            std::fs::create_dir_all(&game).unwrap();
            assert_eq!(anticheat_near(&game), None);
            std::fs::write(game.join(f), "").unwrap();
            assert_eq!(anticheat_near(&game).as_deref(), Some(f));
        }
        std::fs::remove_dir_all(d).unwrap();
        // the program that goes into the game knows them too
        let limiter = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../electron/services/DarkHub.FrameLimiter.cs")).unwrap();
        assert!(limiter.contains(&format!("AntiCheatFiles = {{ {} }}", AC_FILES.map(|f| format!("\"{f}\"")).join(", "))));
    }
    #[test]
    fn a_release_needs_a_published_hash() {
        let mut v = serde_json::json!({"tag_name":"v1","assets":[{"name":"a.zip","browser_download_url":"https://github.com/x/a.zip","digest":format!("sha256:{}","a".repeat(64))}]});
        assert_eq!(asset(&v, |n| n.ends_with(".zip")).unwrap().tag, "v1");
        assert!(asset(&v, |n| n.ends_with(".7z")).is_err());
        v["assets"][0]["digest"] = serde_json::Value::Null;
        assert!(asset(&v, |_| true).is_err());
    }
}
