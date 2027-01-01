//! Archives: what is inside comes out, and files go into a new one. 7-Zip does it, the one that comes with DarkHub or the one
//! of the PC; without either, the `tar` of Windows, which also reads zip, 7z and rar.
use crate::disk::{Kind, inside, split};
use crate::inner;
use crate::shell::{self, Back, Do, Done};
use crate::task::Talk;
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
/// What is done with the files of an archive once they are on the disk.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Then {
    Open,
    Copy,
    Drag,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Work {
    Out(PathBuf, To),
    /// These places of an archive, and not all of it, into a folder.
    Some(Vec<PathBuf>, PathBuf),
    /// The same, into a folder of ours.
    Lend(Vec<PathBuf>, Then),
    /// Only its password is needed, to show this place.
    Look(PathBuf),
    /// Into this new one: its end tells the kind.
    In(Vec<PathBuf>, PathBuf),
}
pub struct Job {
    pub stop: AtomicBool,
    /// Of a hundred.
    pub part: AtomicU32,
    /// It stops before the disk has less than this, or than one part in so many of a small one: a small archive can hold more
    /// than fits in any of them.
    least: (u64, u64),
}
impl Default for Job {
    fn default() -> Self {
        Self { stop: Default::default(), part: Default::default(), least: (300 << 20, 20) }
    }
}
impl Work {
    /// What it is about.
    pub fn about(&self) -> PathBuf {
        match self {
            Self::Out(p, _) | Self::In(_, p) => p.clone(),
            Self::Some(l, _) | Self::Lend(l, _) if l.len() == 1 => l[0].clone(),
            Self::Some(l, _) | Self::Lend(l, _) => l.first().and_then(|p| inner::at(p)).map_or(PathBuf::new(), |x| x.0),
            Self::Look(p) => inner::at(p).map_or_else(|| p.clone(), |x| x.0),
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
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
    /// The disk has no room for it.
    Full,
    Say(String),
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        if let Self::Say(s) = self { f.write_str(s) } else { write!(f, "{self:?}") }
    }
}
impl std::error::Error for Fail {}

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

/// `x.part2.rar` and `x.7z.002`: only the first of them is opened, and it calls the others.
pub fn later(name: &str) -> bool {
    let s = split(name).0;
    split(s).1.to_lowercase().strip_prefix(".part").and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| n > 1)
}
/// What is free in the disk of this folder, and all that it has.
fn room(dir: &Path) -> Option<(u64, u64)> {
    let (mut n, mut all) = (0, 0);
    unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(&windows::core::HSTRING::from(dir.as_os_str()), Some(&mut n), Some(&mut all), None) }.ok()?;
    Some((n, all))
}
/// A stick of 256 MB never has 300 of them free, and takes archives all the same.
fn tight((free, all): (u64, u64), (least, part): (u64, u64)) -> bool {
    free < least.min(all / part)
}

/// The program, and whether it is 7-Zip.
fn engine() -> (PathBuf, bool) {
    let at = |v: &str, rest: &str| std::env::var_os(v).map(|d| PathBuf::from(d).join(rest)).filter(|p| p.is_file());
    sys::bundled("7zip/7z.exe").or_else(|| sys::bundled("vendor/7zip/7z.exe")).or_else(|| at("ProgramFiles", r"7-Zip\7z.exe")).map_or_else(|| (at("SystemRoot", r"System32\tar.exe").unwrap_or_else(|| "tar.exe".into()), false), |p| (p, true))
}

/// Without 7-Zip nobody tells what is inside one.
pub fn seven() -> bool {
    engine().1
}
/// What 7-Zip says is inside, in its words.
pub fn listed(file: &Path, word: Option<&str>) -> Result<String, Fail> {
    let say = |e: std::io::Error| Fail::Say(e.to_string());
    let mut c = proc::hidden(engine().0);
    c.args(["l", "-slt", "-ba", "-sccUTF-8", "--"]).arg(file).stdout(Stdio::piped()).stderr(Stdio::piped());
    if word.is_some() {
        c.stdin(Stdio::piped());
    }
    let mut k = c.spawn().map_err(say)?;
    if let (Some(w), Some(mut i)) = (word, k.stdin.take()) {
        let _ = i.write_all(format!("{w}\n").as_bytes());
    }
    let o = k.wait_with_output().map_err(say)?;
    match o.status.code() {
        Some(0 | 1) => Ok(String::from_utf8_lossy(&o.stdout).into_owned()),
        c => Err(failed(&String::from_utf8_lossy(&o.stderr), c)),
    }
}

/// The last `43%` of what 7-Zip writes over and over.
fn percent(b: &[u8]) -> Option<u32> {
    let end = b.iter().rposition(|c| *c == b'%')?;
    let n = b[..end].iter().rev().take_while(|c| c.is_ascii_digit()).count();
    std::str::from_utf8(&b[end - n..end]).ok()?.parse().ok().filter(|n| *n <= 100)
}
/// `on`: the disk that it fills. What comes back is what it warned about.
fn run(args: &[std::ffi::OsString], on: &Path, word: Option<&str>, job: &Job, tell: &dyn Fn(u32)) -> Result<String, Fail> {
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
    let (mut told, mut turn) = (u32::MAX, 0u32);
    let code = loop {
        let full = turn.is_multiple_of(15) && room(on).is_some_and(|n| tight(n, job.least));
        turn += 1;
        if full || job.stop.load(Relaxed) {
            let _ = k.kill();
            let _ = k.wait();
            return Err(if full { Fail::Full } else { Fail::Stopped });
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
        return Ok(if code == Some(1) { err } else { String::new() });
    }
    Err(failed(&err, code))
}
fn failed(err: &str, code: Option<i32>) -> Fail {
    let low = err.to_lowercase();
    if low.contains("wrong password") || low.contains("encrypted archive") || low.contains("break signaled") || low.contains("passphrase") {
        return Fail::Locked;
    }
    if ["is not archive", "cannot open the file as", "unrecognized archive", "unexpected end of archive", "headers error", "crc failed", "data error"].iter().any(|s| low.contains(s)) {
        return Fail::Broken;
    }
    let l: Vec<&str> = err.lines().map(|l| l.trim().trim_start_matches("ERROR:").trim()).filter(|l| !l.is_empty()).collect();
    Fail::Say(l.last().map_or_else(|| format!("7-Zip: {code:?}"), |l| l.chars().take(200).collect()))
}
/// `-aou`: Linux has `A.txt` and `a.txt` in the same folder, and here the second would take the place of the first.
/// True: the links of a Linux archive stayed out. Windows only lets an administrator make them, and the files come all the same.
/// `only`: a file with the names of what is wanted, and not everything.
fn unpack(file: &Path, into: &Path, only: Option<&Path>, word: Option<&str>, job: &Job, tell: &dyn Fn(u32)) -> Result<bool, Fail> {
    std::fs::create_dir_all(into).map_err(|e| Fail::Say(e.to_string()))?;
    let seven = engine().1;
    let mut args: Vec<std::ffi::OsString> = if seven {
        let mut o = std::ffi::OsString::from("-o");
        o.push(into);
        let mut l: Vec<std::ffi::OsString> = ["x", "-y", "-aou", "-bso0", "-bse2", "-bsp1", "-sccUTF-8"].map(Into::into).into();
        if let Some(list) = only {
            let mut i = std::ffi::OsString::from("-i@");
            i.push(list);
            l.extend(["-spd".into(), "-ssc".into(), "-scsUTF-8".into(), i]); // `*` and capitals are of the names
        }
        l.extend([o, "--".into(), file.into()]);
        l
    } else {
        vec!["-x".into(), "-f".into(), file.into(), "-C".into(), into.into()]
    };
    let mut links = false;
    match run(&args, into, word, job, tell) {
        Err(Fail::Say(s)) if seven && s.contains(" link") => {
            std::fs::remove_dir_all(into).and_then(|()| std::fs::create_dir(into)).map_err(|e| Fail::Say(e.to_string()))?;
            args.insert(1, "-snl-".into());
            run(&args, into, word, job, tell)?;
            links = true;
        }
        r => drop(r?),
    }
    if only.is_some() {
        return Ok(links);
    }
    // `x.tar.gz` has only a `tar` inside, and that is what nobody wants
    let mut l = inside(into).map(|e| e.path());
    if let (true, Some(one), None) = (seven, l.next(), l.next()) && one.is_file() && one.extension().is_some_and(|e| e.eq_ignore_ascii_case("tar")) && !file.extension().is_some_and(|e| ["zip", "7z", "rar"].iter().any(|x| e.eq_ignore_ascii_case(x))) {
        links |= unpack(&one, into, None, None, job, tell)?;
        let _ = std::fs::remove_file(one);
    }
    Ok(links)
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
        for e in inside(&d) {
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
        let temp = std::env::temp_dir();
        let disk = |p: &Path| p.components().next().map(|c| c.as_os_str().to_ascii_lowercase());
        loop {
            let name = format!("DarkHub-{}-{}", std::process::id(), NEXT.fetch_add(1, Relaxed));
            let near = to.join(format!(".{name}"));
            if disk(&temp) != disk(to) && std::fs::create_dir(&near).is_ok() {
                return Ok(Self(near));
            }
            let far = temp.join(name);
            match std::fs::create_dir(&far) {
                Ok(()) => return Ok(Self(far)),
                // of one that was ended in the middle: what is in it would come out with these files
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(Fail::Say(e.to_string())),
            }
        }
    }
}
impl Drop for Aside {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The names that 7-Zip could not read, from its list at the end: `C:\x\a.txt : why`.
fn left_out(warned: &str) -> Option<String> {
    let mut l: Vec<&str> = warned.lines().filter_map(|l| l.split_once(" : ")).map(|x| x.0.rsplit('\\').next().unwrap_or(x.0).trim()).filter(|n| !n.is_empty()).collect();
    l.dedup();
    if warned.trim().is_empty() {
        return None;
    }
    let t = dh_core::i18n::I18n::new(dh_core::settings::lang());
    let some = l.iter().take(3).copied().collect::<Vec<_>>().join(", ");
    Some(if l.is_empty() { t.tx("O compactado ficou incompleto: alguns arquivos não puderam ser lidos.", "The archive is incomplete: some files could not be read.").into() } else { format!("{} {some}{}", t.tx("O compactado ficou SEM estes arquivos, que não puderam ser lidos:", "The archive is WITHOUT these files, which could not be read:"), if l.len() > 3 { "…" } else { "" }) })
}

/// These places of an archive, in a folder that is going away.
fn some(l: &[PathBuf], aside: &Aside, word: Option<&str>, job: &Job, tell: &dyn Fn(u32)) -> Result<Vec<PathBuf>, Fail> {
    let gone = || Fail::Say(dh_core::i18n::I18n::new(dh_core::settings::lang()).tx("Não deu para tirar isto do compactado. Extraia o compactado todo.", "This could not be taken out of the archive. Extract the whole archive.").into());
    let (file, _) = l.first().and_then(|p| inner::at(p)).ok_or_else(gone)?;
    // of a search: what is inside of another one that is chosen comes with it
    let l: Vec<&PathBuf> = l.iter().filter(|p| !l.iter().any(|q| *p != q && p.starts_with(q))).collect();
    let names = inner::names(&file, &l.iter().map(|p| (*p).clone()).collect::<Vec<_>>())?;
    let (into, list) = (aside.0.join("in"), aside.0.join("list.txt"));
    std::fs::write(&list, names.join("\r\n")).map_err(|e| Fail::Say(e.to_string()))?;
    let kept = if word.is_none() { inner::word(&file) } else { None };
    unpack(&file, &into, Some(&list), word.or(kept.as_deref()), job, tell)?;
    if let Some(w) = word {
        inner::keep(&file, w);
    }
    mark(&file, &into);
    let out: Vec<PathBuf> = l.iter().filter_map(|p| Some(into.join(p.strip_prefix(&file).ok()?))).filter(|p| p.exists()).collect();
    if out.len() == l.len() { Ok(out) } else { Err(gone()) }
}
/// These places of an archive, into this folder of ours. Who waits is in the middle of a drop.
pub fn taken(l: &[PathBuf], dir: &Path) -> Result<Vec<PathBuf>, Fail> {
    let aside = Aside::new(dir)?;
    some(l, &aside, None, &Job::default(), &|_| {})?.into_iter().map(|p| {
        let to = free(dir, &p.file_name().unwrap_or_default().to_string_lossy(), "");
        std::fs::rename(&p, &to).map_err(|e| Fail::Say(e.to_string()))?;
        Ok(to)
    }).collect()
}
/// What came out goes to its place: the window asks about what is there already, and Windows for an administrator where it takes one.
fn arrive(l: Vec<PathBuf>, base: PathBuf, over: isize, talk: &Arc<Talk>) -> Done {
    let mut d = shell::work(Do::Move(l, base), over, talk);
    // what undoes it is the Recycle Bin: the folder they came from is gone
    d.back = d.back.into_iter().filter(|b| !matches!(b, Back::Dir(_))).map(|b| if let Back::Move(p, ..) = b { Back::Bin(p) } else { b }).collect();
    d
}

/// Does it and waits. `over`: as in `shell::work`.
pub fn work(w: &Work, word: Option<&str>, job: &Job, over: isize, talk: &Arc<Talk>, tell: &dyn Fn(u32)) -> Result<Done, Fail> {
    match w {
        Work::Out(file, to) => {
            let base = match to {
                To::At(d) => d.clone(),
                _ => file.parent().map(Path::to_path_buf).unwrap_or_default(),
            };
            let aside = Aside::new(&base)?;
            let name = stem(file);
            let into = aside.0.join("in").join(&name);
            let links = unpack(file, &into, None, word, job, tell)?;
            mark(file, &into);
            let mut l: Vec<PathBuf> = inside(&into).map(|e| e.path()).collect();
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
            let mut d = arrive(l, base, over, talk);
            if links && d.error.is_none() && !d.new.is_empty() {
                let t = dh_core::i18n::I18n::new(dh_core::settings::lang());
                d.error = Some(t.tx("Os arquivos foram extraídos. Só ficaram de fora os links do Linux, que o Windows não cria sem administrador.", "The files were extracted. Only the Linux links stayed out: Windows does not make them without administrator.").into());
            }
            Ok(d)
        }
        Work::Some(l, to) => {
            let aside = Aside::new(to)?;
            Ok(arrive(some(l, &aside, word, job, tell)?, to.clone(), over, talk))
        }
        Work::Lend(l, then) => {
            let dir = inner::aside().map_err(|e| Fail::Say(e.to_string()))?;
            let lent = || {
                let aside = Aside::new(&dir)?;
                some(l, &aside, word, job, tell)?.into_iter().map(|p| {
                    let to = free(&dir, &p.file_name().unwrap_or_default().to_string_lossy(), "");
                    std::fs::rename(&p, &to).map_err(|e| Fail::Say(e.to_string()))?;
                    // what is written in it would not go back to the archive: the program says so, and asks for another name
                    if *then == Then::Open && let Ok(m) = std::fs::metadata(&to) {
                        let mut m = m.permissions();
                        m.set_readonly(true);
                        let _ = std::fs::set_permissions(&to, m);
                    }
                    Ok(to)
                }).collect::<Result<Vec<_>, Fail>>()
            };
            let new = lent().inspect_err(|_| _ = std::fs::remove_dir_all(&dir))?;
            Ok(Done { new, ..Default::default() })
        }
        Work::Look(_) => Ok(Done::default()),
        Work::In(files, out) => {
            // the name was free when it was chosen, and a password takes a while to write: what came meanwhile is not ours
            let ours = if out.exists() { new_one(files, &split(&out.to_string_lossy()).1.to_string()) } else { None };
            let out = ours.as_ref().unwrap_or(out);
            if word.is_some() && !engine().1 {
                return Err(Fail::NoWord);
            }
            // of a search, they may be in many folders; inside the archive they are all together
            let mut names = std::collections::HashSet::new();
            if let Some(n) = files.iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy()).find(|n| !names.insert(n.to_lowercase())) {
                let t = dh_core::i18n::I18n::new(dh_core::settings::lang());
                return Err(Fail::Say(format!("{} {n}. {}", t.tx("Há mais de um com o nome", "There is more than one with the name"), t.tx("Mude o nome de um deles ou compacte um de cada vez.", "Give one of them another name or compress one at a time."))));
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
                args = vec!["-a".into(), "-c".into(), "-f".into(), out.into()];
                args.extend(files.iter().filter_map(|p| Some(["-C".into(), p.parent()?.into(), Path::new(".").join(p.file_name()?).into()])).flatten());
            }
            let left = run(&args, out.parent().unwrap_or(out), word, job, tell).inspect_err(|_| {
                let _ = std::fs::remove_file(out);
                let _ = std::fs::remove_file(PathBuf::from(format!("{}.tmp", out.display())));
            })?;
            // somebody may delete the files because they are in the archive: one that is not there has to be told
            Ok(Done { new: vec![out.clone()], back: vec![Back::Bin(out.clone())], error: left_out(&left), ..Default::default() })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::tests::Temp;

    fn go(w: Work, word: Option<&str>) -> Result<Done, Fail> {
        work(&w, word, &Job::default(), 0, &crate::shell::tests::quiet(), &|_| {})
    }
    #[test]
    fn names() {
        for (a, b) in [("x.tar.gz", "x"), ("Ja Vou v1.2.zip", "Ja Vou v1.2"), ("a.part1.rar", "a"), ("b.7z.001", "b"), ("c.party.rar", "c.party"), (".zip", ".zip")] {
            assert_eq!(stem(Path::new(a)), b);
        }
        assert!(later("x.part2.rar") && later("x.Part10.rar") && !later("x.part1.rar") && !later("x.part01.rar") && !later("party.rar"));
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
        assert_eq!(work(&Work::Out(t.0.join("s.zip"), To::Here), None, &job, 0, &crate::shell::tests::quiet(), &|_| {}).unwrap_err(), Fail::Stopped);
    }
    #[test]
    fn what_could_not_be_read_is_told() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = Temp::new("used").with(&["d/", "d/a.txt", "d/preso.txt"]);
        let f = std::fs::File::options().read(true).share_mode(0).open(t.0.join("d/preso.txt")).unwrap();
        for end in ["zip", "7z"] {
            let d = go(Work::In(vec![t.0.join("d")], t.0.join(format!("x.{end}"))), None).unwrap();
            assert!(d.new[0].is_file() && d.error.as_ref().is_some_and(|e| e.contains("preso.txt") && !e.contains("a.txt")), "{d:?}");
        }
        drop(f);
        assert_eq!(go(Work::In(vec![t.0.join("d")], t.0.join("y.zip")), None).unwrap().error, None);
    }
    /// One entry of a `tar`, with any name.
    fn tar(l: &[(&str, &str)]) -> Vec<u8> {
        let mut out = vec![];
        for (name, text) in l {
            let mut h = [0u8; 512];
            h[..name.len()].copy_from_slice(name.as_bytes());
            h[100..107].copy_from_slice(b"0000644");
            h[124..135].copy_from_slice(format!("{:011o}", text.len()).as_bytes());
            h[136..147].copy_from_slice(b"14000000000");
            h[148..156].copy_from_slice(b"        ");
            h[156] = b'0';
            h[257..265].copy_from_slice(b"ustar\x0000");
            let sum: u32 = h.iter().map(|b| u32::from(*b)).sum();
            h[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
            out.extend(h);
            out.extend(text.as_bytes());
            out.resize(out.len().div_ceil(512) * 512, 0);
        }
        out.resize(out.len() + 1024, 0);
        out
    }
    /// An archive made to write outside of the folder where it is opened, or over what is there.
    #[test]
    fn nothing_comes_out_beside_its_folder() {
        let t = Temp::new("bad").with(&["a/", "a/b/", "a/mine.txt"]);
        let evil = tar(&[("../mal1.txt", "x"), ("..\\..\\mal2.txt", "x"), ("C:/mal3-darkhub.txt", "x"), ("/mal4-darkhub.txt", "x"), ("d/../../mal5.txt", "x"), ("bom.txt", "ok")]);
        std::fs::write(t.0.join("a/b/x.tar"), evil).unwrap();
        for to in [To::Folder, To::Here] {
            println!("{:?}", go(Work::Out(t.0.join("a/b/x.tar"), to), None));
        }
        let mut l = vec![];
        crate::disk::search(&t.0, "mal", true, &AtomicBool::new(false), |x| l.extend(x));
        assert!(l.iter().all(|e| e.path.starts_with(t.0.join("a/b"))), "{l:?}");
        assert!(!std::env::temp_dir().join("mal1.txt").exists() && !Path::new(r"C:\mal3-darkhub.txt").exists() && !Path::new(r"C:\mal4-darkhub.txt").exists());
        assert_eq!(std::fs::read_to_string(t.0.join("a/mine.txt")).unwrap(), "a/mine.txt");
    }
    /// Written by hand: a tar with a file and a link to it.
    #[test]
    fn the_links_of_linux_do_not_keep_the_files_in() {
        let t = Temp::new("links");
        let b = all(vec![entry("um.txt", b'0', "", b"oi"), entry("link", b'2', "um.txt", b"")]);
        std::fs::write(t.0.join("x.tar"), b).unwrap();
        let d = go(Work::Out(t.0.join("x.tar"), To::Folder), None).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(std::fs::read(t.0.join("x").join("um.txt")).unwrap(), b"oi");
        // where links can be made it is there; where not, it is told
        assert_eq!(d.error.is_some(), std::fs::symlink_metadata(t.0.join("x").join("link")).is_err(), "{:?}", d.error);
    }
    fn entry(name: &str, kind: u8, to: &str, text: &[u8]) -> Vec<u8> {
        let mut h = vec![0u8; 512];
        for (at, x) in [(0, name.as_bytes()), (100, b"0000644\0"), (108, b"0000000\0"), (116, b"0000000\0"), (124, format!("{:011o}\0", text.len()).as_bytes()), (136, b"00000000000\0"), (148, b"        "), (156, &[kind]), (157, to.as_bytes()), (257, b"ustar\x0000")] {
            h[at..at + x.len()].copy_from_slice(x);
        }
        let sum: u32 = h.iter().map(|b| u32::from(*b)).sum();
        h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        h.extend(text);
        h.resize(h.len().next_multiple_of(512), 0);
        h
    }
    fn all(l: Vec<Vec<u8>>) -> Vec<u8> {
        let mut b = l.concat();
        b.resize(b.len() + 1024, 0);
        b
    }
    fn names_in(d: &Path) -> Vec<String> {
        let mut l: Vec<String> = inside(d).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        l.sort();
        l
    }
    /// Linux keeps `A.txt` beside `a.txt`: whoever deleted the archive after this would have lost one of them.
    #[test]
    fn two_that_are_one_here_both_come_out() {
        let t = Temp::new("caps");
        std::fs::write(t.0.join("c.tar"), all(vec![entry("d/A.txt", b'0', "", b"upper"), entry("d/a.txt", b'0', "", b"lower"), entry("b.txt", b'0', "", b"")])).unwrap();
        let d = go(Work::Out(t.0.join("c.tar"), To::Folder), None).unwrap();
        let l = names_in(&d.new[0].join("d"));
        let mut s: Vec<String> = l.iter().map(|n| std::fs::read_to_string(d.new[0].join("d").join(n)).unwrap()).collect();
        s.sort();
        assert_eq!(s, ["lower", "upper"], "{l:?}");
    }
    /// A link that leads out of the folder, and then a file through it.
    #[test]
    fn a_link_does_not_let_anything_out() {
        let t = Temp::new("out").with(&["mine/", "mine/a.txt"]);
        let mine = t.0.join("mine");
        for (n, to) in ["../mine", "../../../mine", &mine.display().to_string().replace('\\', "/")].iter().enumerate() {
            let f = t.0.join(format!("e{n}.tar"));
            std::fs::write(&f, all(vec![entry("d", b'2', to, b""), entry("d/a.txt", b'0', "", b"bad"), entry("d/b.txt", b'0', "", b"bad"), entry("ok.txt", b'0', "", b"ok")])).unwrap();
            for to in [To::Folder, To::Here] {
                println!("{:?}", go(Work::Out(f.clone(), to), None));
                assert_eq!((names_in(&mine), std::fs::read_to_string(mine.join("a.txt")).unwrap().as_str()), (vec!["a.txt".to_string()], "mine/a.txt"));
            }
        }
        std::fs::write(t.0.join("h.tar"), all(vec![entry("h.txt", b'1', "../mine/a.txt", b""), entry("h.txt", b'0', "", b"bad")])).unwrap();
        println!("{:?}", go(Work::Out(t.0.join("h.tar"), To::Folder), None));
        assert_eq!(std::fs::read_to_string(mine.join("a.txt")).unwrap(), "mine/a.txt");
    }
    #[test]
    fn what_goes_wrong_is_told_in_words() {
        let t = Temp::new("words").with(&["x/", "y/", "x/a.txt", "y/A.txt", "b.txt"]);
        // of a search, two with the same name
        let two = vec![t.0.join("x").join("a.txt"), t.0.join("y").join("A.txt")];
        for end in ["zip", "7z"] {
            let Err(Fail::Say(s)) = go(Work::In(two.clone(), t.0.join(format!("two.{end}"))), None) else { panic!() };
            assert!(s.contains("A.txt") && s.len() > 40, "{s}");
        }
        // changed by a bad disk, cut in the middle, empty, not there, one part missing
        let big: Vec<u8> = (0..150_000u32).flat_map(|n| (n.wrapping_mul(2_654_435_761) ^ n.rotate_left(13)).to_le_bytes()).collect();
        std::fs::write(t.0.join("big.bin"), &big).unwrap();
        go(Work::In(vec![t.0.join("big.bin"), t.0.join("b.txt")], t.0.join("c.zip")), None).unwrap();
        let mut b = std::fs::read(t.0.join("c.zip")).unwrap();
        b[5000] ^= 0xFF;
        std::fs::write(t.0.join("bent.zip"), &b).unwrap();
        std::fs::write(t.0.join("cut.zip"), &b[..b.len() / 2]).unwrap();
        std::fs::write(t.0.join("zero.zip"), "").unwrap();
        assert!(proc::hidden(engine().0).args(["a", "-v200k", "-mx0"]).arg(t.0.join("v.7z")).arg(t.0.join("big.bin")).output().unwrap().status.success());
        assert!(go(Work::Out(t.0.join("v.7z.001"), To::Folder), None).unwrap().new[0].join("big.bin").is_file());
        std::fs::remove_file(t.0.join("v.7z.002")).unwrap();
        for f in ["bent.zip", "cut.zip", "zero.zip", "v.7z.001"] {
            assert_eq!(go(Work::Out(t.0.join(f), To::At(t.0.join("x"))), None).unwrap_err(), Fail::Broken, "{f}");
        }
        let Err(Fail::Say(s)) = go(Work::Out(t.0.join("gone.zip"), To::Folder), None) else { panic!() };
        assert!(!s.contains("ERROR") && s.len() > 10, "{s}");
        assert_eq!(names_in(&t.0.join("x")), ["a.txt"], "nothing half done stays");
    }
    /// Names that Windows does not take, and a folder in a folder in a folder.
    #[test]
    fn strange_names_and_long_places_come_out() {
        let t = Temp::new("odd");
        std::fs::write(t.0.join("o.tar"), all(["CON.txt", "fim.txt. ", "a:b.txt", "a?b*.txt", ".oculto", "ok é 🙂.txt"].iter().map(|n| entry(n, b'0', "", n.as_bytes())).collect())).unwrap();
        assert_eq!(names_in(&go(Work::Out(t.0.join("o.tar"), To::Folder), None).unwrap().new[0]).len(), 6);
        let deep = std::iter::repeat_n("uma pasta com um nome bem comprido", 9).collect::<PathBuf>();
        std::fs::create_dir_all(t.0.join("long").join(&deep)).unwrap();
        std::fs::write(t.0.join("long").join(&deep).join("a.txt"), "deep").unwrap();
        go(Work::In(vec![t.0.join("long")], t.0.join("l.7z")), None).unwrap();
        let d = go(Work::Out(t.0.join("l.7z"), To::Folder), None).unwrap();
        assert_eq!(std::fs::read_to_string(d.new[0].join("long").join(&deep).join("a.txt")).unwrap(), "deep");
    }
    /// Given up in the middle: what comes out is all or nothing, and nothing stays in the temporary folder.
    #[test]
    fn given_up_in_the_middle_nothing_stays() {
        let t = Temp::new("middle").with(&["to/"]);
        let big: Vec<u8> = (0..12_000_000u32).flat_map(|n| (n.wrapping_mul(2_654_435_761) ^ n.rotate_left(13)).to_le_bytes()).collect();
        std::fs::write(t.0.join("big.bin"), &big).unwrap();
        let halt = |w: Work| {
            // the first time that it tells how far it is, 7-Zip has just begun
            let job = Job::default();
            work(&w, None, &job, 0, &crate::shell::tests::quiet(), &|_| job.stop.store(true, Relaxed)).map(|d| d.new)
        };
        assert_eq!(halt(Work::In(vec![t.0.join("big.bin")], t.0.join("b.7z"))), Err(Fail::Stopped));
        assert_eq!(names_in(&t.0), ["big.bin", "to"]);
        assert!(proc::hidden(engine().0).args(["a", "-mx1"]).arg(t.0.join("b.7z")).arg(t.0.join("big.bin")).output().unwrap().status.success());
        let r = halt(Work::Out(t.0.join("b.7z"), To::At(t.0.join("to"))));
        assert_eq!((r, names_in(&t.0.join("to")).len()), (Err(Fail::Stopped), 0));
        let ours = format!("DarkHub-{}-", std::process::id());
        // the other tests have theirs: the ones as large as this
        assert!(!inside(&std::env::temp_dir()).filter(|e| e.file_name().to_string_lossy().starts_with(&ours)).any(|e| crate::disk::weigh(&e.path(), &AtomicBool::new(false)).is_some_and(|w| w.2 > 1 << 20)));
    }
    #[test]
    fn a_small_disk_takes_archives_too() {
        let least = Job::default().least;
        let mb = |n: u64| n << 20;
        assert!(!tight((mb(200), mb(256)), least) && tight((mb(5), mb(256)), least));
        assert!(tight((mb(250), mb(500_000)), least) && !tight((mb(400), mb(500_000)), least));
    }
    #[test]
    fn it_stops_before_the_disk_is_full() {
        let t = Temp::new("full").with(&["a.txt"]);
        let job = Job { least: (u64::MAX, 1), ..Default::default() };
        let out = t.0.join("x.zip");
        assert_eq!(work(&Work::In(vec![t.0.join("a.txt")], out.clone()), None, &job, 0, &crate::shell::tests::quiet(), &|_| {}).unwrap_err(), Fail::Full);
        assert!(!out.exists());
        go(Work::In(vec![t.0.join("a.txt")], out.clone()), None).unwrap();
        assert_eq!(work(&Work::Out(out, To::Folder), None, &job, 0, &crate::shell::tests::quiet(), &|_| {}).unwrap_err(), Fail::Full);
        assert!(!t.0.join("x").exists());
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
