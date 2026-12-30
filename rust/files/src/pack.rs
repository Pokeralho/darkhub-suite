//! Archives: what is inside comes out, and files go into a new one. 7-Zip does it, the one that comes with DarkHub or the one
//! of the PC; without either, the `tar` of Windows, which also reads zip, 7z and rar.
use crate::disk::{Kind, split};
use crate::shell::{self, Back, Do, Done};
use dh_core::{proc, sys};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub enum To {
    /// Beside the archive, loose.
    Here,
    /// Beside the archive, in a folder with its name.
    Folder,
    At(PathBuf),
}
#[derive(Clone, Debug, PartialEq)]
pub enum Work {
    Out(PathBuf, To),
    /// Into this new one: its end tells the kind.
    In(Vec<PathBuf>, PathBuf),
}
#[derive(Default)]
pub struct Job {
    pub stop: AtomicBool,
    /// Of a hundred.
    pub part: AtomicU32,
}
#[derive(Debug, PartialEq)]
pub enum Fail {
    /// It has a password, or another one.
    Locked,
    Stopped,
    /// Nothing that can be read as an archive.
    Broken,
    Empty,
    /// The password of a zip has only the plain letters.
    Letters,
    /// Without 7-Zip there are no passwords.
    NoWord,
    Say(String),
}

/// Can something come out of it?
pub fn opens(name: &str) -> bool {
    let n = name.to_lowercase();
    Kind::of(&n) == Kind::Archive || n.ends_with(".iso") || n.ends_with(".img")
}
/// `x.tar.gz`, `x.part1.rar` and `x.7z.001` are all `x`.
pub fn stem(p: &Path) -> String {
    let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut s = split(&name).0;
    if let (a, e) = split(s) && !a.is_empty() {
        let low = e.to_lowercase();
        if low == ".tar" || low.strip_prefix(".part").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) || name.ends_with(".001") && Kind::of(s) == Kind::Archive {
            s = a;
        }
    }
    let s = s.trim().trim_end_matches('.');
    if s.is_empty() { "x".into() } else { s.into() }
}
/// `name.zip`, or `name (2).zip` when there is one.
fn free(dir: &Path, name: &str, end: &str) -> PathBuf {
    (1..).map(|n| dir.join(if n == 1 { format!("{name}{end}") } else { format!("{name} ({n}){end}") })).find(|p| !p.exists()).unwrap_or_default()
}
/// The name of a new one: of the only thing in it, or of the folder they are all in.
pub fn new_one(l: &[PathBuf], end: &str) -> Option<PathBuf> {
    let dir = l.first()?.parent()?;
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
    let base = if let [one] = l { name(one).map(|n| if one.is_dir() { n } else { split(&n).0.into() }) } else { name(dir) };
    Some(free(dir, &base.unwrap_or_else(|| "DarkHub".into()), end))
}

/// The program, and whether it is 7-Zip.
fn engine() -> (PathBuf, bool) {
    let at = |v: &str, rest: &str| std::env::var_os(v).map(|d| PathBuf::from(d).join(rest)).filter(|p| p.is_file());
    sys::bundled("7zip/7z.exe").or_else(|| sys::bundled("vendor/7zip/7z.exe")).or_else(|| at("ProgramFiles", r"7-Zip\7z.exe")).map_or_else(|| (at("SystemRoot", r"System32\tar.exe").unwrap_or_else(|| "tar.exe".into()), false), |p| (p, true))
}

/// The last `43%` of what 7-Zip writes over and over.
fn percent(b: &[u8]) -> Option<u32> {
    let end = b.iter().rposition(|c| *c == b'%')?;
    let n = b[..end].iter().rev().take_while(|c| c.is_ascii_digit()).count();
    std::str::from_utf8(&b[end - n..end]).ok()?.parse().ok().filter(|n| *n <= 100)
}
fn run(args: &[std::ffi::OsString], word: Option<&str>, job: &Job, tell: &dyn Fn(u32)) -> Result<(), Fail> {
    let (exe, seven) = engine();
    let mut c = proc::hidden(exe);
    c.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    if word.is_some() {
        c.stdin(Stdio::piped()); // never on the command line, which every program can read
    }
    let mut k = c.spawn().map_err(|e| Fail::Say(e.to_string()))?;
    if let (Some(w), Some(mut i)) = (word, k.stdin.take()) {
        let _ = i.write_all(format!("{w}\n{w}\n").as_bytes()); // a new one is asked twice
    }
    let part = Arc::new(AtomicU32::new(0));
    let (mut o, mut e, p) = (k.stdout.take(), k.stderr.take(), part.clone());
    let out = std::thread::spawn(move || {
        let mut b = [0; 4096];
        while let Some(n) = o.as_mut().and_then(|o| o.read(&mut b).ok()).filter(|n| *n > 0) {
            if let Some(x) = percent(&b[..n]) {
                p.store(x, Relaxed);
            }
        }
    });
    let err = std::thread::spawn(move || {
        let (mut b, mut all) = ([0; 4096], vec![]);
        while let Some(n) = e.as_mut().and_then(|e| e.read(&mut b).ok()).filter(|n| *n > 0) {
            if all.len() < 64_000 {
                all.extend(&b[..n]);
            }
        }
        String::from_utf8_lossy(&all).into_owned()
    });
    let mut told = u32::MAX;
    let code = loop {
        if job.stop.load(Relaxed) {
            let _ = k.kill();
            let _ = k.wait();
            return Err(Fail::Stopped);
        }
        match k.try_wait() {
            Ok(Some(c)) => break c.code(),
            Ok(None) => {}
            Err(e) => return Err(Fail::Say(e.to_string())),
        }
        let p = part.load(Relaxed);
        if p != std::mem::replace(&mut told, p) {
            tell(p);
        }
        std::thread::sleep(Duration::from_millis(30));
    };
    let _ = out.join();
    let err = err.join().unwrap_or_default();
    // 1: only warnings
    if code == Some(0) || seven && code == Some(1) {
        return Ok(());
    }
    let low = err.to_lowercase();
    if low.contains("wrong password") || low.contains("encrypted archive") || low.contains("break signaled") || low.contains("passphrase") {
        return Err(Fail::Locked);
    }
    if ["is not archive", "cannot open the file as", "unrecognized archive", "unexpected end of archive", "headers error"].iter().any(|s| low.contains(s)) {
        return Err(Fail::Broken);
    }
    let l: Vec<&str> = err.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    Err(Fail::Say(l.iter().rev().find(|l| l.starts_with("ERROR")).or(l.last()).map_or_else(|| format!("{code:?}"), |l| l.chars().take(200).collect())))
}
fn unpack(file: &Path, into: &Path, word: Option<&str>, job: &Job, tell: &dyn Fn(u32)) -> Result<(), Fail> {
    std::fs::create_dir_all(into).map_err(|e| Fail::Say(e.to_string()))?;
    let seven = engine().1;
    let args: Vec<std::ffi::OsString> = if seven {
        let mut o = std::ffi::OsString::from("-o");
        o.push(into);
        let mut l: Vec<std::ffi::OsString> = ["x", "-y", "-bso0", "-bse2", "-bsp1", "-sccUTF-8"].map(Into::into).into();
        l.extend([o, "--".into(), file.into()]);
        l
    } else {
        vec!["-x".into(), "-f".into(), file.into(), "-C".into(), into.into()]
    };
    run(&args, word, job, tell)?;
    // `x.tar.gz` has only a `tar` inside, and that is what nobody wants
    let mut l = std::fs::read_dir(into).into_iter().flatten().flatten().map(|e| e.path());
    if let (true, Some(one), None) = (seven, l.next(), l.next()) && one.is_file() && one.extension().is_some_and(|e| e.eq_ignore_ascii_case("tar")) && !file.extension().is_some_and(|e| ["zip", "7z", "rar"].iter().any(|x| e.eq_ignore_ascii_case(x))) {
        unpack(&one, into, None, job, tell)?;
        let _ = std::fs::remove_file(one);
    }
    Ok(())
}
/// Writes it down beside the file, which keeps its date and stays read only if it was.
#[allow(clippy::permissions_set_readonly_false)] // Windows: only the attribute
fn stamp(file: &Path, at: &std::ffi::OsStr, zone: &[u8]) {
    let Ok(m) = std::fs::metadata(file) else { return };
    let (was, mut open) = (m.permissions(), m.permissions());
    if was.readonly() {
        open.set_readonly(false);
        let _ = std::fs::set_permissions(file, open);
    }
    let _ = std::fs::write(at, zone);
    if let (Ok(t), Ok(f)) = (m.modified(), std::fs::File::options().write(true).open(file)) {
        let _ = f.set_modified(t);
    }
    if was.readonly() {
        let _ = std::fs::set_permissions(file, was);
    }
}
/// Windows remembers what came from the internet, and asks before it runs: what was inside came from there too.
fn mark(file: &Path, dir: &Path) {
    let beside = |p: &Path| {
        let mut s = p.as_os_str().to_owned();
        s.push(":Zone.Identifier");
        s
    };
    let Ok(zone) = std::fs::read(beside(file)) else { return };
    let mut next = vec![dir.to_path_buf()];
    while let Some(d) = next.pop() {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => next.push(e.path()),
                Ok(t) if t.is_file() => stamp(&e.path(), &beside(&e.path()), &zone),
                _ => {}
            }
        }
    }
}

/// A folder only for this, gone at the end.
struct Aside(PathBuf);
impl Aside {
    /// On the disk where the files go, so that they only change place at the end.
    fn new(to: &Path) -> Result<Self, Fail> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("DarkHub-{}-{}", std::process::id(), NEXT.fetch_add(1, Relaxed));
        let temp = std::env::temp_dir();
        let disk = |p: &Path| p.components().next().map(|c| c.as_os_str().to_ascii_lowercase());
        let near = to.join(format!(".{name}"));
        if disk(&temp) != disk(to) && std::fs::create_dir(&near).is_ok() {
            return Ok(Self(near));
        }
        let far = temp.join(name);
        std::fs::create_dir_all(&far).map_err(|e| Fail::Say(e.to_string()))?;
        Ok(Self(far))
    }
}
impl Drop for Aside {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Does it and waits. `over`: as in `shell::work`.
pub fn work(w: &Work, word: Option<&str>, job: &Job, over: isize, tell: &dyn Fn(u32)) -> Result<Done, Fail> {
    match w {
        Work::Out(file, to) => {
            let base = match to {
                To::At(d) => d.clone(),
                _ => file.parent().map(Path::to_path_buf).unwrap_or_default(),
            };
            let aside = Aside::new(&base)?;
            let name = stem(file);
            let into = aside.0.join("in").join(&name);
            unpack(file, &into, word, job, tell)?;
            mark(file, &into);
            let mut l: Vec<PathBuf> = std::fs::read_dir(&into).into_iter().flatten().flatten().map(|e| e.path()).collect();
            if l.is_empty() {
                return Err(Fail::Empty);
            }
            if *to == To::Folder {
                // a folder with the same name inside does not go into another one
                let one = l.first().filter(|p| l.len() == 1 && p.is_dir() && p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(&name))).cloned();
                let from = one.unwrap_or(into);
                let last = free(&base, &name, "");
                let ready = aside.0.join("out").join(last.file_name().unwrap_or_default());
                let _ = std::fs::create_dir(aside.0.join("out"));
                std::fs::rename(from, &ready).map_err(|e| Fail::Say(e.to_string()))?;
                l = vec![ready];
            }
            // Windows asks about what is there already, and for an administrator where it takes one
            let mut d = shell::work(Do::Move(l, base), over, over == 0);
            // what undoes it is the Recycle Bin: the folder they came from is gone
            d.back = d.back.into_iter().map(|b| if let Back::Move(p, ..) = b { Back::Bin(p) } else { b }).collect();
            Ok(d)
        }
        Work::In(files, out) => {
            // the name was free when it was chosen, and a password takes a while to write: what came meanwhile is not ours
            let ours = if out.exists() { new_one(files, &split(&out.to_string_lossy()).1.to_string()) } else { None };
            let out = ours.as_ref().unwrap_or(out);
            if word.is_some() && !engine().1 {
                return Err(Fail::NoWord);
            }
            let aside = Aside::new(&std::env::temp_dir())?;
            let zip = out.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"));
            if zip && word.is_some_and(|w| !w.is_ascii()) {
                return Err(Fail::Letters);
            }
            let mut args: Vec<std::ffi::OsString>;
            if engine().1 {
                let list = aside.0.join("list.txt"); // many names do not fit in a command
                std::fs::write(&list, files.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\r\n")).map_err(|e| Fail::Say(e.to_string()))?;
                args = ["a", if zip { "-tzip" } else { "-t7z" }, "-y", "-bso0", "-bse2", "-bsp1", "-scsUTF-8", "-sccUTF-8", "-spd"].map(Into::into).into();
                if word.is_some() {
                    args.push("-p".into());
                    args.push(if zip { "-mem=AES256" } else { "-mhe=on" }.into());
                }
                let mut at = std::ffi::OsString::from("@");
                at.push(&list);
                args.extend([out.into(), at]);
            } else {
                args = vec!["-a".into(), "-c".into(), "-f".into(), out.into(), "-C".into(), files[0].parent().unwrap_or(Path::new("")).into()];
                args.extend(files.iter().filter_map(|p| p.file_name()).map(|n| Path::new(".").join(n).into()));
            }
            if let Err(e) = run(&args, word, job, tell) {
                let _ = std::fs::remove_file(out);
                let _ = std::fs::remove_file(PathBuf::from(format!("{}.tmp", out.display())));
                return Err(e);
            }
            Ok(Done { new: vec![out.clone()], back: vec![Back::Bin(out.clone())], error: None })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::tests::Temp;

    fn go(w: Work, word: Option<&str>) -> Result<Done, Fail> {
        work(&w, word, &Job::default(), 0, &|_| {})
    }
    #[test]
    fn names() {
        for (a, b) in [("x.tar.gz", "x"), ("Ja Vou v1.2.zip", "Ja Vou v1.2"), ("a.part1.rar", "a"), ("b.7z.001", "b"), ("c.party.rar", "c.party"), (".zip", ".zip")] {
            assert_eq!(stem(Path::new(a)), b);
        }
        assert!(opens("A.ZIP") && opens("x.rar") && opens("w.iso") && opens("x.tgz") && !opens("x.exe"));
        assert_eq!((percent(b"\r 43% 12 - a\r\r 57%"), percent(b"x%"), percent(b"-")), (Some(57), None, None));
    }
    #[test]
    fn in_and_out_again() {
        let t = Temp::new("pack").with(&["pasta/", "pasta/é a.txt", "@b.txt"]);
        let at = |s: &str| t.0.join(s);
        let attrib = |a: &str, p: &Path| assert!(proc::hidden("attrib").arg(a).arg(p).status().unwrap().success());
        std::fs::File::options().write(true).open(at("@b.txt")).unwrap().set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_500_000_000)).unwrap();
        attrib("+r", &at("@b.txt"));
        for end in [".zip", ".7z"] {
            let out = new_one(&[at("pasta"), at("@b.txt")], end).unwrap();
            assert_eq!(out.parent(), Some(&*t.0));
            let d = go(Work::In(vec![at("pasta"), at("@b.txt")], out.clone()), None).unwrap();
            assert_eq!((d.new, d.back), (vec![out.clone()], vec![Back::Bin(out.clone())]));
            // the name was taken meanwhile: another one, and that one stays as it is
            let size = std::fs::metadata(&out).unwrap().len();
            let d = go(Work::In(vec![at("pasta"), at("@b.txt")], out.clone()), None).unwrap();
            assert!(d.new[0] != out && d.new[0].is_file() && std::fs::metadata(&out).unwrap().len() == size);
            std::fs::remove_file(&d.new[0]).unwrap();
            let old = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_500_000_000);
            let _ = std::fs::write(format!("{}:Zone.Identifier", out.display()), "[ZoneTransfer]\r\nZoneId=3\r\n");
            // in a folder with its name, and again beside that one
            let d = go(Work::Out(out.clone(), To::Folder), None).unwrap();
            let dir = d.new[0].clone();
            assert_eq!((dir.clone(), d.back), (t.0.join(stem(&out)), vec![Back::Bin(dir.clone())]));
            assert_eq!(std::fs::read_to_string(dir.join("pasta/é a.txt")).unwrap(), "pasta/é a.txt");
            let b = dir.join("@b.txt");
            assert!(std::fs::read_to_string(format!("{}:Zone.Identifier", b.display())).unwrap().contains("ZoneId=3"), "it still came from the internet");
            let m = std::fs::metadata(&b).unwrap();
            assert!(m.permissions().readonly() && m.modified().unwrap().duration_since(old).unwrap().as_secs() < 3, "{m:?}");
            attrib("-r", &b);
            let two = go(Work::Out(out.clone(), To::Folder), None).unwrap().new[0].clone();
            assert!(two.to_string_lossy().ends_with(" (2)"), "{two:?}");
            std::fs::remove_dir_all(two).unwrap();
            // loose, somewhere else
            let to = at(&format!("to{end}"));
            std::fs::create_dir(&to).unwrap();
            assert_eq!(go(Work::Out(out, To::At(to.clone())), None).unwrap().new.len(), 2);
            assert!(to.join("@b.txt").is_file());
            std::fs::remove_dir_all(dir).unwrap();
        }
        // the folder inside has the name of the archive: not one in the other
        let one = new_one(&[at("pasta")], ".zip").unwrap();
        assert_eq!(one, at("pasta.zip"));
        go(Work::In(vec![at("pasta")], one.clone()), None).unwrap();
        let d = go(Work::Out(one, To::Folder), None).unwrap();
        assert!(d.new[0].join("é a.txt").is_file(), "{d:?}");
        assert!(!std::fs::read_dir(&t.0).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(".DarkHub")));
    }
    #[test]
    fn a_password_is_asked_and_what_is_broken_says_so() {
        let t = Temp::new("locked").with(&["a.txt", "bad.zip"]);
        for (end, word) in [("zip", "senha 1"), ("7z", "sênha 1")] {
            let out = t.0.join(format!("s.{end}"));
            go(Work::In(vec![t.0.join("a.txt")], out.clone()), Some(word)).unwrap();
            assert_eq!(go(Work::Out(out.clone(), To::Folder), None).unwrap_err(), Fail::Locked);
            assert_eq!(go(Work::Out(out.clone(), To::Folder), Some("other")).unwrap_err(), Fail::Locked);
            assert!(!t.0.join("s").exists());
            let d = go(Work::Out(out, To::Folder), Some(word)).unwrap();
            assert_eq!(std::fs::read_to_string(d.new[0].join("a.txt")).unwrap(), "a.txt");
            std::fs::remove_dir_all(&d.new[0]).unwrap();
        }
        assert_eq!(go(Work::In(vec![t.0.join("a.txt")], t.0.join("n.zip")), Some("é")).unwrap_err(), Fail::Letters);
        assert_eq!(go(Work::Out(t.0.join("bad.zip"), To::Here), None).unwrap_err(), Fail::Broken);
        let job = Job::default();
        job.stop.store(true, Relaxed);
        assert_eq!(work(&Work::Out(t.0.join("s.zip"), To::Here), None, &job, 0, &|_| {}).unwrap_err(), Fail::Stopped);
    }
    #[test]
    fn a_tar_inside_another_comes_out_whole() {
        let t = Temp::new("tar").with(&["in/", "in/a.txt"]);
        let out = t.0.join("x.tar.gz");
        assert!(proc::hidden(PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\tar.exe")).args(["-czf", &out.display().to_string(), "-C", &t.0.display().to_string(), "in"]).status().unwrap().success());
        let d = go(Work::Out(out, To::Folder), None).unwrap();
        assert!(d.new[0].ends_with("x") && d.new[0].join("in/a.txt").is_file() && !d.new[0].join("x.tar").exists(), "{d:?}");
    }
}
