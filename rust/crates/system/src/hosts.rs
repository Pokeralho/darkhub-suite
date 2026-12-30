//! The Windows hosts file: DarkHub's own marked blocks, everything outside them kept byte for byte, and a copy before
//! each change.
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const BEGIN: &str = "# >>> DarkHub Suite community blocklists BEGIN";
pub const END: &str = "# <<< DarkHub Suite community blocklists END >>>";
pub const TRACK: (&str, &str) = ("# DarkHub Tracking Blocker - BEGIN", "# DarkHub Tracking Blocker - END");
pub const OLD_SHIELD: (&str, &str) = ("# DarkHub Anti-Phishing Shield - BEGIN", "# DarkHub Anti-Phishing Shield - END");
/// Windows reads the whole file again after each change, with no name resolution meanwhile: 10 s at this size, minutes
/// beyond it (measured). Bigger lists belong to a filtering DNS.
pub const MAX: usize = 10_000;
pub const WARN: usize = 5_000;

static LOCK: Mutex<()> = Mutex::new(());

pub fn path() -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join(r"System32\drivers\etc\hosts")
}

/// Text of the file. Old ANSI files go in and out through the same one-byte mapping, so no byte changes.
#[derive(Clone, PartialEq, Debug)]
pub struct Hosts {
    pub text: String,
    ansi: bool,
}

impl Hosts {
    fn from(b: Vec<u8>) -> Self {
        String::from_utf8(b).map_or_else(|e| Self { text: e.as_bytes().iter().map(|b| char::from(*b)).collect(), ansi: true }, |text| Self { text, ansi: false })
    }
    fn bytes(&self) -> Vec<u8> {
        if self.ansi && self.text.chars().all(|c| (c as u32) < 256) { self.text.chars().map(|c| c as u8).collect() } else { self.text.clone().into_bytes() }
    }
    pub fn with(&self, text: String) -> Self {
        Self { text, ansi: self.ansi }
    }
}

pub fn read() -> Result<Hosts, String> {
    read_from(&path())
}
fn read_from(file: &Path) -> Result<Hosts, String> {
    match std::fs::read(file) {
        Ok(b) => Ok(Hosts::from(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Hosts { text: String::new(), ansi: false }),
        Err(e) => Err(e.to_string()),
    }
}

fn backup_dir() -> PathBuf {
    dh_core::settings::data_dir().join("hosts-backups")
}

/// Newest first; the oldest one is the file from before the first change and is never removed.
pub fn backups() -> Vec<PathBuf> {
    copies(&backup_dir())
}
fn copies(dir: &Path) -> Vec<PathBuf> {
    let mut l: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "bak")).collect();
    l.sort();
    l.reverse();
    l
}

pub fn read_backup(p: &Path) -> Result<String, String> {
    std::fs::read(p).map(|b| Hosts::from(b).text).map_err(|e| e.to_string())
}

/// Changes the file: copies the current one first, replaces it in one step and reads it back.
pub fn change(edit: impl FnOnce(&Hosts) -> Result<String, String>) -> Result<(), String> {
    let _g = LOCK.lock();
    if !dh_core::sys::elevated() {
        return Err("administrator".into());
    }
    if swap(&path(), &backup_dir(), 60, edit)? {
        let mut c = dh_core::proc::hidden(dh_optimizer::win::system32("ipconfig.exe"));
        c.arg("/flushdns");
        let _ = dh_core::proc::output(c, std::time::Duration::from_secs(60)); // names in the cache only live a little longer
    }
    Ok(())
}
/// False: there was nothing to change. `tries`: half a second each, while others hold the file.
fn swap(file: &Path, dir: &Path, tries: u32, edit: impl FnOnce(&Hosts) -> Result<String, String>) -> Result<bool, String> {
    let old = read_from(file)?;
    let new = old.with(edit(&old)?);
    if new == old {
        return Ok(false);
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    // whole or not at all: half of one could stay for ever as "the file from before the first change"
    dh_core::settings::write_atomic(&dir.join(format!("hosts-{}.bak", chrono::Local::now().format("%Y%m%d-%H%M%S%3f"))), &old.bytes()).map_err(|e| e.to_string())?;
    let all = copies(dir);
    for p in all.iter().take(all.len().saturating_sub(1)).skip(20) {
        let _ = std::fs::remove_file(p);
    }
    let tmp = file.with_file_name(format!("hosts.{}.tmp", crate::random_hex::<6>().map_err(|e| e.to_string())?));
    if let Err(e) = std::fs::write(&tmp, new.bytes()) {
        let _ = std::fs::remove_file(&tmp); // a full disk
        return Err(e.to_string());
    }
    // who locks this file with rights of its own, or as read-only, finds it locked after the change too
    if let Some((r, t)) = std::fs::File::open(file).ok().and_then(|f| crate::acl::read(&f).ok()).zip(crate::acl::open(&tmp).ok()) {
        let _ = crate::acl::write(&t, &r);
    }
    let locked = file.metadata().is_ok_and(|m| m.permissions().readonly());
    let lock = |on: bool| if locked && let Ok(m) = file.metadata() {
        let mut p = m.permissions();
        p.set_readonly(on);
        let _ = std::fs::set_permissions(file, p);
    };
    lock(false);
    // right after a change the DNS service and the antivirus hold the file for a while
    let mut r = Ok(());
    for _ in 0..tries {
        r = std::fs::rename(&tmp, file);
        if r.is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    lock(true);
    if let Err(e) = r {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    // the bytes: a file of an old Windows can turn into UTF-8 with this change, and reads as another kind
    if std::fs::read(file).is_ok_and(|b| b == new.bytes()) { Ok(true) } else { Err("hosts-not-written".into()) }
}

/// Every active "address name name..." line.
pub fn entries(text: &str) -> impl Iterator<Item = (&str, Vec<&str>)> {
    text.lines().filter_map(|l| {
        let mut w = l.split('#').next()?.split_whitespace();
        Some((w.next()?, w.collect())).filter(|(_, n): &(&str, Vec<&str>)| !n.is_empty())
    })
}

pub fn has(text: &str, m: (&str, &str)) -> bool {
    text.contains(m.0) && text.contains(m.1)
}

pub fn tracking(h: &Hosts) -> bool {
    has(&h.text, TRACK)
}

/// Takes out every block between two markers. A block without its end is an error: nobody knows where it stops.
pub fn strip(text: &str, m: (&str, &str)) -> Result<String, String> {
    let mut t = text.to_string();
    // in the middle of a line it is ours when its own numbers follow: up to 1.2.0 a block could be joined to the line before it
    while let Some(i) = t.match_indices(m.0).map(|x| x.0).find(|i| *i == 0 || t.as_bytes()[i - 1] == b'\n' || t[i + m.0.len()..].starts_with(" | ")) {
        let end = i + t[i..].find(m.1).ok_or("unterminated-block")? + m.1.len();
        let end = end + if t[end..].starts_with("\r\n") { 2 } else { usize::from(t[end..].starts_with('\n')) };
        let eol = if t.contains("\r\n") { "\r\n" } else { "\n" };
        let first = t[i..].lines().next().unwrap_or("");
        let (ended, joined, more) = (first.contains("| nl=1"), i > 0 && t.as_bytes()[i - 1] != b'\n', end < t.len());
        // the header remembers when we had to end the user's last line ourselves. What follows needs that end: it stays, and
        // when that is a block of ours, its header is the one that remembers now
        let before = if ended && !joined && !more { i - if t[..i].ends_with("\r\n") { 2 } else { usize::from(i > 0) } } else { i };
        t.replace_range(before..end, if joined && more { eol } else { "" });
        let next = before + if joined && more { eol.len() } else { 0 };
        if (ended || joined) && more && [BEGIN, TRACK.0, OLD_SHIELD.0].iter().any(|h| t[next..].starts_with(h)) {
            let line = t[next..].lines().next().unwrap_or("").len();
            if let Some(n) = t[next..next + line].find("| nl=0") {
                t.replace_range(next + n..next + n + 6, "| nl=1");
            }
        }
    }
    Ok(t)
}

fn append(base: &str, header: &str, lines: impl Iterator<Item = String>, end: &str) -> String {
    let eol = if base.contains("\r\n") || !base.contains('\n') { "\r\n" } else { "\n" };
    let nl = !base.is_empty() && !base.ends_with('\n');
    let mut o = String::from(base);
    if nl {
        o += eol;
    }
    o += &format!("{header} | nl={}{eol}", u8::from(nl));
    for l in lines {
        o += &l;
        o += eol;
    }
    o + end + eol
}

/// A fresh community block. Names the user already mapped are left to them. Too many names: refused, never cut.
pub fn community(text: &str, names: &[String], sources: &str) -> Result<(String, usize), String> {
    let base = strip(text, (BEGIN, END))?;
    let mine: HashSet<String> = entries(&base).flat_map(|e| e.1).map(str::to_lowercase).collect();
    let mut seen = HashSet::new();
    let l: Vec<&String> = names.iter().filter(|n| !mine.contains(*n) && seen.insert(*n)).collect();
    if l.len() > MAX {
        return Err(format!("too-many:{}:{MAX}", l.len()));
    }
    let head = format!("{BEGIN} | entries={} | updated={} | sources={sources}", l.len(), chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ"));
    Ok((append(&base, &head, l.iter().map(|n| format!("0.0.0.0 {n}")), END), l.len()))
}

/// How many names the community block holds now; None without a block.
pub fn community_count(text: &str) -> Option<usize> {
    let i = text.find(BEGIN)?;
    let b = &text[i..];
    Some(b[..b.find(END).unwrap_or(b.len())].lines().filter(|l| l.starts_with("0.0.0.0 ")).count())
}

pub fn block_trackers(text: &str, names: &[String]) -> Result<String, String> {
    Ok(append(&strip(text, TRACK)?, TRACK.0, names.iter().map(|n| format!("0.0.0.0 {n}")), TRACK.1))
}

/// (added, removed) lines, for review before saving.
pub fn diff(old: &str, new: &str) -> (Vec<String>, Vec<String>) {
    let l = |t: &str| t.lines().map(|l| l.trim_end().to_string()).filter(|l| !l.trim().is_empty()).collect::<Vec<_>>();
    let minus = |a: &[String], b: &[String]| {
        let mut b = b.to_vec();
        a.iter().filter(|x| b.iter().position(|y| y == *x).map(|i| b.swap_remove(i)).is_none()).cloned().collect::<Vec<_>>()
    };
    let (a, b) = (l(old), l(new));
    (minus(&b, &a), minus(&a, &b))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blocks_come_and_go_without_touching_the_rest() {
        let names = ["a.com".to_string(), "b.com".into(), "mine.com".into(), "a.com".into()];
        for user in ["", "127.0.0.1 localhost\r\n10.0.0.2 Mine.com # x", "1.1.1.1 z\n", "# only comment"] {
            let (t, n) = community(user, &names, "x").unwrap();
            assert_eq!(n, if user.contains("Mine") { 2 } else { 3 });
            assert_eq!(community_count(&t), Some(n));
            // applying again replaces the block, and both blocks live together
            let t = community(&t, &names, "x").unwrap().0;
            let t = block_trackers(&t, &names[..1]).unwrap();
            assert!(has(&t, TRACK));
            assert_eq!(strip(&strip(&t, TRACK).unwrap(), (BEGIN, END)).unwrap(), user);
        }
        assert!(strip(&format!("x\n{BEGIN}\n0.0.0.0 a"), (BEGIN, END)).is_err());
        // the format the Electron edition writes
        let old = format!("u\r\n{BEGIN} | nl=1 | entries=1 | updated= | sources=a\r\n# Managed\r\n0.0.0.0 a\r\n{END}\r\n");
        assert_eq!(strip(&old, (BEGIN, END)).unwrap(), "u");
        let many: Vec<String> = (0..=MAX).map(|i| format!("h{i}.com")).collect();
        assert!(community("", &many, "").unwrap_err().starts_with("too-many:10001"));
    }
    #[test]
    fn blocks_leave_in_any_order_and_the_file_comes_back() {
        let names = ["a.com".to_string(), "b.com".into()];
        for user in ["10.0.0.2 mine", "10.0.0.2 mine\r\n", "x\n10.0.0.2 mine", ""] {
            let c = |t: &str| community(t, &names, "x").unwrap().0;
            let t = block_trackers(&c(user), &names).unwrap();
            // the first one leaves while the other stays, or is applied again
            let one = strip(&t, (BEGIN, END)).unwrap();
            assert!(one.lines().any(|l| l.starts_with(TRACK.0)) && one.starts_with(user), "{one}");
            assert_eq!(strip(&one, TRACK).unwrap(), user);
            let again = c(&t);
            assert_eq!(strip(&strip(&again, TRACK).unwrap(), (BEGIN, END)).unwrap(), user);
            assert_eq!(strip(&strip(&again, (BEGIN, END)).unwrap(), TRACK).unwrap(), user);
            // a line that another program put after ours is still a line
            let more = strip(&format!("{}1.2.3.4 other\r\n", c(user)), (BEGIN, END)).unwrap();
            assert!(more.lines().any(|l| l == "1.2.3.4 other"), "{more:?}");
        }
        // what 1.2.0 joined comes apart
        let joined = format!("u{} | nl=0\r\n0.0.0.0 a\r\n{}\r\n", TRACK.0, TRACK.1);
        assert_eq!(strip(&joined, TRACK).unwrap(), "u");
        assert_eq!(strip(&format!("{joined}1.2.3.4 z\r\n"), TRACK).unwrap(), "u\r\n1.2.3.4 z\r\n");
        assert_eq!(strip(&format!("# about {}\n", TRACK.0), TRACK).unwrap(), format!("# about {}\n", TRACK.0), "words of the person");
    }
    #[test]
    fn the_file_is_copied_replaced_and_locked_again() {
        struct Base(PathBuf);
        impl Drop for Base {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let b = Base(std::env::temp_dir().join(format!("dh-hosts-{}", std::process::id())));
        std::fs::create_dir_all(&b.0).unwrap();
        let (f, d) = (b.0.join("hosts"), b.0.join("copies"));
        let left = || std::fs::read_dir(&b.0).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".tmp")).count();
        // it does not exist yet
        assert_eq!(swap(&f, &d, 1, |_| Ok("a\r\n".into())), Ok(true));
        // letters of an old Windows, and a change that no longer fits in them
        let ansi = b"10.0.0.1 pc # impress\xe3o\r\n";
        std::fs::write(&f, ansi).unwrap();
        assert_eq!(swap(&f, &d, 1, |h| Ok(h.text.clone() + "1.1.1.1 b\r\n")), Ok(true));
        assert_eq!(std::fs::read(&f).unwrap(), [&ansi[..], b"1.1.1.1 b\r\n"].concat());
        for (new, bytes) in [("only ascii\r\n", "only ascii\r\n"), ("# \u{4e2d}\r\n", "# \u{4e2d}\r\n")] {
            std::fs::write(&f, ansi).unwrap();
            assert_eq!(swap(&f, &d, 1, |_| Ok(new.into())), Ok(true));
            assert_eq!(std::fs::read(&f).unwrap(), bytes.as_bytes());
        }
        assert_eq!(read_backup(&copies(&d)[0]).unwrap(), "10.0.0.1 pc # impress\u{e3}o\r\n");
        // nothing to change, or a refusal: no copy and no write
        let n = copies(&d).len();
        assert_eq!(swap(&f, &d, 1, |h| Ok(h.text.clone())), Ok(false));
        assert_eq!(swap(&f, &d, 1, |_| Err("no".into())), Err("no".into()));
        assert_eq!(copies(&d).len(), n);
        // read-only, with a right of its own
        assert!(std::process::Command::new("icacls").arg(&f).args(["/deny", "*S-1-1-0:(X)"]).output().unwrap().status.success());
        let lock = |on| {
            let mut p = f.metadata().unwrap().permissions();
            p.set_readonly(on);
            std::fs::set_permissions(&f, p).unwrap();
        };
        lock(true);
        let rights = || crate::acl::read(&std::fs::File::open(&f).unwrap()).unwrap();
        let was = rights();
        assert_eq!(swap(&f, &d, 1, |_| Ok("locked\r\n".into())), Ok(true));
        assert!(f.metadata().unwrap().permissions().readonly() && rights() == was && std::fs::read(&f).unwrap() == b"locked\r\n");
        // in use: it says so, and the file is as it was
        use std::os::windows::fs::OpenOptionsExt;
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&f).unwrap();
        assert!(swap(&f, &d, 1, |_| Ok("other".into())).is_err());
        drop(held);
        assert!(f.metadata().unwrap().permissions().readonly() && std::fs::read(&f).unwrap() == b"locked\r\n" && left() == 0);
        lock(false);
        // the first copy stays for ever, the others up to twenty
        for i in 0..25 {
            swap(&f, &d, 1, |_| Ok(format!("{i}"))).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        let l = copies(&d);
        assert!(l.len() <= 22 && read_backup(l.last().unwrap()).unwrap().is_empty(), "{}", l.len());
    }
    #[test]
    fn ansi_bytes_survive() {
        let b = b"10.0.0.1 pc # impress\xe3o\r\n".to_vec();
        let h = Hosts::from(b.clone());
        assert_eq!(h.bytes(), b);
        assert_eq!(entries(&h.text).count(), 1);
    }
    #[test]
    fn difference_by_line() {
        assert_eq!(diff("a\nb\nb\n", "b\nc\n"), (vec!["c".to_string()], vec!["a".to_string(), "b".into()]));
    }
}
