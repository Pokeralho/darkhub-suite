//! Copying by ourselves: the engine of Windows takes about ten times as long with many small files. What does not go by here
//! (a link, one without permission, a disk without room) is left for that one, which knows what to do or what to say.
use crate::shell::{Back, notify};
use crate::task::{Step, Talk, key};
use std::collections::HashSet;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::core::{HSTRING, Result};

/// Of what ended here.
#[derive(Default)]
pub struct Went {
    pub new: Vec<PathBuf>,
    pub back: Vec<Back>,
    /// What is left for Windows.
    pub left: Vec<Step>,
    /// Folders that get empty once it did it.
    pub husks: Vec<PathBuf>,
}
/// A path with no limit of 260 letters.
fn long(p: &Path) -> HSTRING {
    let s = p.to_string_lossy().replace('/', "\\");
    // a name that is not Unicode does not go through a String
    if s.starts_with(r"\\?\") || s.contains('\u{FFFD}') {
        HSTRING::from(p.as_os_str())
    } else if let Some(net) = s.strip_prefix(r"\\") {
        HSTRING::from(format!(r"\\?\UNC\{net}"))
    } else {
        HSTRING::from(format!(r"\\?\{s}"))
    }
}
/// The disk or the share where it is. Where a folder is another disk, moving falls to Windows, that finds it out.
fn disk(p: &Path) -> Option<String> {
    p.components().next().map(|c| c.as_os_str().to_string_lossy().to_lowercase())
}
struct File {
    from: PathBuf,
    to: PathBuf,
    size: u64,
}
/// What is in one of the steps. None: there is something in it that is for Windows.
fn walk(s: &Step, talk: &Talk) -> Option<(Vec<(PathBuf, PathBuf)>, Vec<File>)> {
    let (mut dirs, mut files, mut next) = (vec![], vec![], vec![(s.from.clone(), s.dest())]);
    while let Some((from, to)) = next.pop() {
        let m = std::fs::symlink_metadata(&from).ok().filter(|m| !m.is_symlink() && !talk.stopped())?;
        if !m.is_dir() {
            files.push(File { from, to, size: m.len() });
            continue;
        }
        for e in std::fs::read_dir(&from).ok()? {
            let e = e.ok()?;
            next.push((e.path(), to.join(e.file_name())));
        }
        dirs.push((from, to));
    }
    Some((dirs, files))
}
struct Far<'a> {
    talk: &'a Talk,
    size: (u64, u64),
    items: (u64, u64),
}
impl Far<'_> {
    fn tell(&self, now: u64) {
        let done = self.size.0 + now;
        let part = if self.size.1 > 0 { done as f32 / self.size.1 as f32 } else { self.items.0 as f32 / self.items.1.max(1) as f32 };
        self.talk.progress(part, (done, self.size.1), self.items);
    }
}
unsafe extern "system" fn far(_: i64, done: i64, _: i64, _: i64, _: u32, _: LPPROGRESS_ROUTINE_CALLBACK_REASON, _: HANDLE, _: HANDLE, data: *const c_void) -> COPYPROGRESSROUTINE_PROGRESS {
    let f = unsafe { &*data.cast::<Far>() };
    f.tell(done as u64);
    if f.talk.stopped() { PROGRESS_CANCEL } else { PROGRESS_CONTINUE }
}
fn copy(from: &Path, to: &Path, f: &Far) -> Result<()> {
    unsafe { CopyFileExW(&long(from), &long(to), Some(far), Some((&raw const *f).cast()), None, COPY_FILE_FAIL_IF_EXISTS) }
}
/// The new one is whole before the old one goes away: stopping in the middle loses neither.
fn replace(from: &Path, to: &Path, f: &Far) -> Result<()> {
    let aside = (0..).map(|n| to.with_file_name(format!("~darkhub-{}-{n}.tmp", std::process::id()))).find(|p| std::fs::symlink_metadata(p).is_err()).unwrap_or_default();
    let r = copy(from, &aside, f).and_then(|()| unsafe { MoveFileExW(&long(&aside), &long(to), MOVEFILE_REPLACE_EXISTING) });
    if r.is_err() {
        erase(&aside);
    }
    r
}
fn erase(p: &Path) -> bool {
    std::fs::remove_file(p).is_ok() || unsafe {
        // one that is read-only
        let _ = SetFileAttributesW(&long(p), FILE_ATTRIBUTE_NORMAL);
        std::fs::remove_file(p).is_ok()
    }
}
fn room(dir: &Path) -> Option<u64> {
    let mut n = 0;
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(dir.as_os_str()), Some(&mut n), None, None) }.ok()?;
    Some(n)
}

/// Copies them, or moves them to another disk. `over`: the ones that take the place of another.
pub fn run(steps: Vec<Step>, moving: bool, over: &HashSet<String>, talk: &Talk) -> Went {
    let mut w = Went::default();
    let mut ours = vec![];
    for s in steps {
        // inside a disk what moves only changes its name, and a folder does not go into itself
        let same = moving && disk(&s.from) == disk(&s.to);
        let own = key(&s.to).starts_with(&format!("{}\\", key(&s.from))) || key(&s.to) == key(&s.from);
        match if same || own { None } else { walk(&s, talk) } {
            Some(x) => ours.push((s, x)),
            None => w.left.push(s),
        }
    }
    let all = |f: fn(&File) -> u64| ours.iter().flat_map(|o| &o.1.1).map(f).sum::<u64>();
    let mut f = Far { talk, size: (0, all(|f| f.size)), items: (0, all(|_| 1)) };
    // it would fill the disk only to fail at the end: Windows says what is missing
    if ours.first().and_then(|o| room(&o.0.to)).is_some_and(|r| r < f.size.1) {
        w.left.extend(ours.into_iter().map(|o| o.0));
        return w;
    }
    for (s, (dirs, files)) in ours {
        if talk.stopped() {
            break;
        }
        let (dest, whole) = (s.dest(), !dirs.is_empty());
        // the folders first, from the outside in, with the icon and the attributes of the ones they come from
        let made = dirs.iter().all(|(from, to)| unsafe { CreateDirectoryExW(&long(from), &long(to), None) }.is_ok() || std::fs::create_dir(to).is_ok());
        if !made {
            // what came of them is empty
            dirs.iter().rev().for_each(|d| _ = std::fs::remove_dir(&d.1));
            f.size.1 -= files.iter().map(|f| f.size).sum::<u64>();
            f.items.1 -= files.len() as u64;
            w.left.push(s);
            continue;
        }
        let (mut failed, mut stayed, mut went) = (0, false, vec![]);
        for x in &files {
            if talk.stopped() {
                break;
            }
            talk.item(crate::app::named(&x.from));
            let r = if over.contains(&key(&x.to)) { replace(&x.from, &x.to, &f) } else { copy(&x.from, &x.to, &f) };
            if r.is_ok() {
                if moving && erase(&x.from) {
                    went.push(x);
                } else {
                    stayed |= moving;
                }
            } else if !talk.stopped() {
                failed += 1;
                if let Some(to) = x.to.parent() {
                    let name = if whole { None } else { s.name.clone() };
                    w.left.push(Step { from: x.from.clone(), to: to.into(), name });
                }
            }
            f.size.0 += x.size;
            f.items.0 += 1;
            f.tell(0);
        }
        if moving && !talk.stopped() {
            // the ones with something still in them stay
            dirs.iter().rev().for_each(|d| _ = std::fs::remove_dir(&d.0));
            if failed > 0 {
                w.husks.extend(dirs.iter().map(|d| d.0.clone()));
            }
        }
        let there = std::fs::symlink_metadata(&dest).is_ok();
        if !there || !whole && (failed > 0 || talk.stopped()) {
            continue;
        }
        if !over.contains(&key(&dest)) {
            match (moving, s.from.parent(), s.from.file_name()) {
                (false, ..) => w.back.push(Back::Bin(dest.clone())),
                // half of it here and half there: each goes back to its folder
                _ if stayed || failed > 0 || talk.stopped() => {
                    w.back.extend(dirs.iter().map(|d| Back::Dir(d.0.clone())));
                    w.back.extend(went.iter().filter_map(|x| Some(Back::Move(x.to.clone(), x.from.parent()?.into(), x.from.file_name()?.to_string_lossy().into_owned()))));
                }
                (_, Some(d), Some(n)) => w.back.push(Back::Move(dest.clone(), d.into(), n.to_string_lossy().into_owned())),
                _ => {}
            }
        }
        notify(&s.to);
        w.new.push(dest);
    }
    w
}
