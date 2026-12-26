//! Reads a drive or folder into a tree that is drawn while it grows. Only folder listings are read: no file is opened, links to
//! other folders are not followed, and what lives only in the cloud is not fetched.
use crate::diskfilter::{category, class_of, segments};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::fs::OpenOptions;
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Instant;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, HANDLE};
use windows::Win32::Storage::FileSystem::{FileFullDirectoryInfo, FileFullDirectoryRestartInfo, FileIdExtdDirectoryInfo, FileIdExtdDirectoryRestartInfo, GetCompressedFileSizeW, GetFileInformationByHandleEx, GetVolumeInformationByHandleW, INVALID_FILE_SIZE};
use windows::Win32::System::IO::DeviceIoControl;
use windows::core::HSTRING;

// attributes of Windows
const FOLDER: u32 = 0x10;
const SPARSE: u32 = 0x200;
const REPARSE: u32 = 0x400;
/// The content is only in the cloud (or on tape): reading it, or listing it when it is a folder, would bring it here.
const AWAY: u32 = 0x1000 | 0x4_0000 | 0x40_0000;

// state of an item
const DIR: u8 = 1;
const DENIED: u8 = 2;
const CLOUD: u8 = 4;
const TWIN: u8 = 8;
const GONE: u8 = 16;

/// Folders inside folders, at most. No real path of Windows gets near it, and walking the tree must not run out of stack.
const DEEP: usize = 400;

/// A file or folder. Kept small on purpose: a system drive has more than a million of them. What changes while the map grows is atomic.
pub struct Node {
    pub name: Box<str>,
    size: AtomicU64,
    kids: OnceLock<Box<Kids>>,
    /// Modified, created and accessed, in seconds since 1970; 0 is unknown.
    pub times: [u32; 3],
    pub attr: u32,
    /// Number of its record on an NTFS drive, the same for every name of a file; 0 is unknown.
    id: u32,
    /// Category and class, the indexes of `diskfilter`.
    kind: u8,
    state: AtomicU8,
}
/// What a folder has. The list appears whole and never changes, so an index in it always means the same item.
struct Kids {
    list: Box<[Node]>,
    files: AtomicU32,
    dirs: AtomicU32,
    /// Folders of the list that are not read to the end.
    open: AtomicU32,
}
impl Kids {
    fn new(list: Vec<Node>, files: u32, dirs: u32, open: usize) -> Box<Self> {
        Box::new(Self { list: list.into(), files: files.into(), dirs: dirs.into(), open: (open as u32).into() })
    }
}

impl Node {
    fn is(&self, bit: u8) -> bool {
        self.state.load(Relaxed) & bit != 0
    }
    pub fn dir(&self) -> bool {
        self.is(DIR)
    }
    /// Windows did not let it be listed, or not to the end.
    pub fn denied(&self) -> bool {
        self.is(DENIED)
    }
    /// Is, or has inside, a file whose content is only in the cloud.
    pub fn cloud(&self) -> bool {
        self.is(CLOUD)
    }
    /// Another name of a file that was already counted: it takes no more room.
    pub fn twin(&self) -> bool {
        self.is(TWIN)
    }
    /// Room it takes on the disk.
    pub fn size(&self) -> u64 {
        self.size.load(Relaxed)
    }
    pub fn category(&self) -> usize {
        usize::from(self.kind >> 4)
    }
    pub fn class(&self) -> usize {
        usize::from(self.kind & 15)
    }
    /// Files inside; 1 for a file.
    pub fn files(&self) -> u32 {
        if self.dir() { self.kids.get().map_or(0, |k| k.files.load(Relaxed)) } else { 1 }
    }
    pub fn dirs(&self) -> u32 {
        self.kids.get().map_or(0, |k| k.dirs.load(Relaxed))
    }
    /// Everything below it is known.
    pub fn done(&self) -> bool {
        !self.dir() || self.kids.get().is_some_and(|k| k.open.load(Relaxed) == 0)
    }
    /// The whole list, for an index; `here` is what to show.
    pub fn list(&self) -> &[Node] {
        self.kids.get().map_or(&[], |k| &k.list)
    }
    /// What is in the folder, with the index of each item in its list.
    pub fn here(&self) -> impl Iterator<Item = (u32, &Node)> {
        self.list().iter().enumerate().filter(|(_, n)| !n.is(GONE)).map(|(i, n)| (i as u32, n))
    }
    /// The indexes that lead to an item.
    pub fn find<S: AsRef<str>>(&self, names: &[S]) -> Option<Vec<u32>> {
        let mut n = self;
        names.iter().map(|s| {
            let (i, c) = n.here().find(|(_, c)| *c.name == *s.as_ref())?;
            n = c;
            Some(i)
        }).collect()
    }
    pub fn follow(&self, place: &[u32]) -> Option<&Node> {
        place.iter().try_fold(self, |n, i| n.list().get(*i as usize))
    }
    pub fn at<S: AsRef<str>>(&self, names: &[S]) -> Option<&Node> {
        self.follow(&self.find(names)?)
    }
    /// Every file below, with its folder.
    pub fn each<'a>(&'a self, dir: &Path, f: &mut impl FnMut(&Path, &'a Node)) {
        for (_, c) in self.here() {
            if c.dir() { c.each(&dir.join(&*c.name), f) } else { f(dir, c) }
        }
    }

    /// The same item without what it has inside, for a tree of only what a filter lets through.
    pub fn bare(&self) -> Node {
        Node { name: self.name.clone(), size: AtomicU64::new(self.size()), kids: OnceLock::new(), times: self.times, attr: self.attr, id: 0, kind: self.kind, state: AtomicU8::new(self.state.load(Relaxed)) }
    }
    /// With these items inside, and the totals they make.
    pub fn with(self, list: Vec<Node>) -> Node {
        let sum = |f: fn(&Node) -> u32| list.iter().map(f).sum();
        let (files, dirs) = (sum(Node::files), sum(|n| n.dirs() + u32::from(n.dir())));
        let cloud = if list.iter().any(Node::cloud) { CLOUD } else { 0 };
        let size: u64 = list.iter().map(Node::size).sum();
        Node { size: size.into(), kids: Kids::new(list, files, dirs, 0).into(), state: (self.state.load(Relaxed) & !CLOUD | cloud).into(), ..self }
    }

    /// An item left its place on the disk: its room leaves every folder above it. Gives the bytes that left this tree. None: it is
    /// not here any more.
    pub fn forget<S: AsRef<str>>(&self, names: &[S]) -> Option<u64> {
        let place = self.find(names).filter(|p| !p.is_empty())?;
        let above: Vec<&Node> = (0..place.len()).filter_map(|n| self.follow(&place[..n])).collect();
        let gone = self.follow(&place)?;
        gone.state.fetch_or(GONE, Relaxed);
        for n in above {
            n.size.fetch_sub(gone.size(), Relaxed);
            if let Some(k) = n.kids.get() {
                k.files.fetch_sub(gone.files(), Relaxed);
                k.dirs.fetch_sub(gone.dirs() + u32::from(gone.dir()), Relaxed);
            }
        }
        // a file with another name that stays is still on the disk: that name carries its size from now on
        let mut left = HashMap::new();
        let mut note = |n: &Node| if n.id > 0 && n.size() > 0 { left.insert(n.id, n.size()); };
        if gone.dir() { gone.each(Path::new(""), &mut |_, n| note(n)) } else { note(gone) }
        let mut moved = 0;
        if !left.is_empty() {
            self.pass_on(&mut left, &mut vec![], &mut moved);
        }
        Some(gone.size() - moved)
    }
    fn pass_on<'a>(&'a self, left: &mut HashMap<u32, u64>, above: &mut Vec<&'a Node>, moved: &mut u64) {
        above.push(self);
        for (_, c) in self.here() {
            if c.dir() {
                c.pass_on(left, above, moved);
            } else if c.twin() && let Some(size) = left.remove(&c.id) {
                c.state.fetch_and(!TWIN, Relaxed);
                above.iter().chain([&c]).for_each(|n| _ = n.size.fetch_add(size, Relaxed));
                *moved += size;
            }
        }
        above.pop();
    }
}

/// The path on the disk of an item of the tree.
pub fn real<S: AsRef<str>>(root: &Node, names: &[S]) -> PathBuf {
    names.iter().fold(PathBuf::from(&*root.name), |p, s| p.join(s.as_ref()))
}

// ---- Windows ----

/// Asks the volume of a drive letter something. The handle reads nothing, so it needs no rights. Gives how many numbers came.
pub fn control(letter: char, code: u32, question: &[u32], answer: &mut [u32]) -> Option<usize> {
    let f = OpenOptions::new().access_mode(0).share_mode(3).open(format!(r"\\.\{letter}:")).ok()?;
    let mut n = 0;
    // SAFETY: both buffers are ours and go with their sizes.
    unsafe { DeviceIoControl(HANDLE(f.as_raw_handle()), code, Some(question.as_ptr().cast()), size_of_val(question) as u32, Some(answer.as_mut_ptr().cast()), size_of_val(answer) as u32, Some(&mut n), None) }.ok()?;
    Some(n as usize / 4)
}

/// Opens a folder for its list, itself and not where it leads when it is a link.
fn open(path: &str) -> std::io::Result<std::fs::File> {
    // FILE_LIST_DIRECTORY and SYNCHRONIZE; shared with everybody; FILE_FLAG_BACKUP_SEMANTICS and FILE_FLAG_OPEN_REPARSE_POINT
    OpenOptions::new().access_mode(0x10_0001).share_mode(7).custom_flags(0x220_0000).open(path)
}

struct Entry {
    name: String,
    attr: u32,
    tag: u32,
    len: u64,
    alloc: u64,
    times: [u32; 3],
    id: u32,
}
/// The records in one answer of Windows: `FILE_ID_EXTD_DIR_INFO` with `ids`, else `FILE_FULL_DIR_INFO`. They only differ at the end.
fn records(b: &[u8], ids: bool, f: &mut impl FnMut(Entry)) {
    let (tag, name) = if ids { (68, 88) } else { (64, 68) };
    let mut at = 0;
    while let Some(r) = b.get(at..).filter(|r| r.len() >= name) {
        let short = |o: usize| u32::from_le_bytes([r[o], r[o + 1], r[o + 2], r[o + 3]]);
        let long = |o: usize| u64::from(short(o)) | u64::from(short(o + 4)) << 32;
        // 100 ns steps since 1601
        let secs = |o: usize| u32::try_from((long(o) / 10_000_000).saturating_sub(11_644_473_600)).unwrap_or(0);
        let Some(text) = r.get(name..name + short(60) as usize) else { return };
        let text = char::decode_utf16(text.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]))).map(|c| c.unwrap_or('\u{fffd}')).collect();
        f(Entry { name: text, attr: short(56), tag: short(tag), len: long(40), alloc: long(48), times: [secs(24), secs(8), secs(16)], id: if ids { short(72) } else { 0 } });
        match short(0) as usize {
            0 => return,
            next => at += next,
        }
    }
}
fn listing(path: &str, ids: bool, buf: &mut [u64], f: &mut impl FnMut(Entry)) -> std::io::Result<()> {
    let dir = open(path)?;
    let size = size_of_val(buf);
    let (mut class, next) = if ids { (FileIdExtdDirectoryRestartInfo, FileIdExtdDirectoryInfo) } else { (FileFullDirectoryRestartInfo, FileFullDirectoryInfo) };
    loop {
        // SAFETY: the buffer is ours, goes with its size and is aligned for the records.
        if let Err(e) = unsafe { GetFileInformationByHandleEx(HANDLE(dir.as_raw_handle()), class, buf.as_mut_ptr().cast(), size as u32) } {
            // the root of an empty drive says "file not found"
            let end = [ERROR_NO_MORE_FILES, ERROR_FILE_NOT_FOUND].iter().any(|x| e.code() == x.to_hresult());
            return if end { Ok(()) } else { Err(e.into()) };
        }
        // SAFETY: the same memory, seen as bytes.
        records(unsafe { std::slice::from_raw_parts(buf.as_ptr().cast(), size) }, ids, f);
        class = next;
    }
}

/// Room of a file that the listing says has none. The ones that Windows packs on its own (CompactOS, `compact /exe`) look like any
/// other file there, and only this question knows how small they are. It does not open the content.
fn packed(dir: &str, name: &str) -> Option<u64> {
    let mut high = 0;
    // SAFETY: the text and the number are ours.
    let low = unsafe { GetCompressedFileSizeW(&HSTRING::from(format!("{}\\{name}", dir.trim_end_matches('\\'))), Some(&mut high)) };
    // one that is really this long has the same low half as an error: the caller falls back to the length, which is right for it
    (low != INVALID_FILE_SIZE).then(|| u64::from(high) << 32 | u64::from(low))
}

/// Which records were already counted, one bit each. Pieces of a million appear when they are needed.
struct Seen(Vec<OnceLock<Box<[AtomicU64]>>>);
impl Seen {
    fn new() -> Self {
        Self((0..4096).map(|_| OnceLock::new()).collect())
    }
    /// Marks it; true when it already was.
    fn again(&self, id: u32) -> bool {
        let piece = self.0[id as usize >> 20].get_or_init(|| (0..1 << 14).map(|_| AtomicU64::new(0)).collect());
        let bit = 1 << (id & 63);
        piece[(id as usize & 0xf_ffff) >> 6].fetch_or(bit, Relaxed) & bit != 0
    }
}

/// What the first thread finds out about the place.
struct Base {
    /// Without links on the way, and in the form that Windows takes to the letter: names that end in a point or a space work.
    path: String,
    /// Only on a drive of this PC with NTFS: elsewhere the number of a file does not say that two names are the same one.
    seen: Option<Seen>,
    threads: usize,
}
impl Base {
    fn of(root: &str) -> Self {
        let path = std::fs::canonicalize(root).map_or_else(|_| exact(root), |p| p.to_string_lossy().into_owned());
        let letter = path.strip_prefix(r"\\?\").filter(|r| r.as_bytes().get(1) == Some(&b':')).and_then(|r| r.chars().next());
        let ntfs = letter.is_some() && open(&path).is_ok_and(|d| {
            let mut name = [0u16; 32];
            // SAFETY: the text goes with its size.
            unsafe { GetVolumeInformationByHandleW(HANDLE(d.as_raw_handle()), None, None, None, None, Some(&mut name)) }.is_ok() && String::from_utf16_lossy(&name).trim_end_matches('\0') == "NTFS"
        });
        // a spinning disk loses its time going back and forth between threads
        let threads = match letter.and_then(spins) {
            Some(true) => 2,
            None => 4,
            Some(false) => std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(4, 8),
        };
        Self { path, seen: ntfs.then(Seen::new), threads }
    }
}
/// `IOCTL_STORAGE_QUERY_PROPERTY` with `StorageDeviceSeekPenaltyProperty`: the answer has 12 bytes and the flag is the ninth.
fn spins(letter: char) -> Option<bool> {
    let mut a = [0; 3];
    control(letter, 0x2D_1400, &[7, 0, 0], &mut a).filter(|n| *n >= 3).map(|_| a[2] & 0xff != 0)
}
fn exact(p: &str) -> String {
    if p.starts_with(r"\\?\") { p.into() } else if let Some(r) = p.strip_prefix(r"\\") { format!(r"\\?\UNC\{r}") } else { format!(r"\\?\{p}") }
}

// ---- reading ----

/// A folder to read: how late it comes, its turn, the folder that has it and its index there (`ROOT`: that folder itself).
type Next = Reverse<(u32, u32, Arc<[u32]>, u32)>;
const ROOT: u32 = u32::MAX;

struct Queue {
    heap: BinaryHeap<Next>,
    turn: u32,
    /// Threads with a folder in their hands, and all there are.
    busy: usize,
    alive: usize,
    since: Option<Instant>,
}

pub struct Scan {
    pub root: Arc<Node>,
    /// Folders that Windows did not let be listed.
    pub denied: AtomicU32,
    /// Milliseconds of reading, without the pauses.
    pub spent: AtomicU64,
    /// Why the place itself could not be read.
    pub fail: OnceLock<std::io::Error>,
    /// Bytes used and free of a whole drive, 0 of anything else. It is known before the first file is.
    pub room: OnceLock<(u64, u64)>,
    base: OnceLock<Base>,
    queue: Mutex<Queue>,
    more: Condvar,
    stop: AtomicBool,
    live: AtomicBool,
    /// Called when the threads leave.
    wake: Box<dyn Fn() + Send + Sync>,
}
impl Scan {
    /// Starts to read a drive or folder. The first node has its whole path as name.
    pub fn start(path: &Path, wake: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        let name = path.to_string_lossy().into_owned();
        let kind = kind(&segments(&name), &name, true);
        let root = Node { name: name.into(), size: AtomicU64::new(0), kids: OnceLock::new(), times: [0; 3], attr: FOLDER, id: 0, kind, state: AtomicU8::new(DIR) };
        let heap = BinaryHeap::from([Reverse((0, 0, Arc::from([]), ROOT))]);
        let s = Arc::new(Self {
            root: Arc::new(root),
            denied: AtomicU32::new(0),
            spent: AtomicU64::new(0),
            fail: OnceLock::new(),
            room: OnceLock::new(),
            base: OnceLock::new(),
            queue: Mutex::new(Queue { heap, turn: 0, busy: 0, alive: 0, since: None }),
            more: Condvar::new(),
            stop: AtomicBool::new(false),
            live: AtomicBool::new(false),
            wake: Box::new(wake),
        });
        s.go();
        s
    }
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
    /// Threads are at work and nobody asked them to stop.
    pub fn reading(&self) -> bool {
        self.live.load(Relaxed) && !self.stop.load(Relaxed)
    }
    /// The threads leave after the folder they have in hand; what is still to be read waits for `go`.
    pub fn pause(&self) {
        self.stop.store(true, Relaxed);
        let _q = self.queue(); // nobody is between looking at `stop` and going to sleep
        self.more.notify_all();
    }
    /// Starts, or goes on after a pause.
    pub fn go(self: &Arc<Self>) {
        let mut q = self.queue();
        self.stop.store(false, Relaxed);
        if q.heap.is_empty() && q.busy == 0 {
            return;
        }
        q.since.get_or_insert_with(Instant::now);
        q.alive += 1;
        self.live.store(true, Relaxed);
        let me = self.clone();
        if std::thread::Builder::new().spawn(move || me.crew()).is_err() {
            self.leave(q);
        }
    }
    /// Finds out how many threads the place takes, and starts the ones that are missing.
    fn crew(self: Arc<Self>) {
        self.room.get_or_init(|| {
            let root = Path::new(&*self.root.name);
            let of = if root.parent().is_none() { crate::diskdrives::room(root) } else { None };
            of.map_or((0, 0), |(total, free)| (total.saturating_sub(free), free))
        });
        let threads = self.base.get_or_init(|| Base::of(&self.root.name)).threads;
        let mut q = self.queue();
        while q.alive <= threads {
            let me = self.clone();
            if std::thread::Builder::new().spawn(move || me.work()).is_err() {
                break;
            }
            q.alive += 1;
        }
        self.leave(q);
    }
    fn leave(&self, mut q: MutexGuard<Queue>) {
        q.alive -= 1;
        if q.alive == 0 {
            if let Some(t) = q.since.take() {
                self.spent.fetch_add(t.elapsed().as_millis() as u64, Relaxed);
            }
            self.live.store(false, Relaxed);
            drop(q);
            (self.wake)();
        }
    }
    fn work(&self) {
        dh_core::work::quiet();
        let mut buf = vec![0u64; 8192];
        let mut q = self.queue();
        while !self.stop.load(Relaxed) {
            if let Some(Reverse((late, _, dir, i))) = q.heap.pop() {
                q.busy += 1;
                drop(q);
                let place: Arc<[u32]> = if i == ROOT { dir } else { dir.iter().copied().chain([i]).collect() };
                let subs = self.read(&place, &mut buf);
                // Big folders with few others inside come first: they fill the map. Thousands of brothers are nearly always tiny
                let late = late + 16 + subs.len() as u32;
                q = self.queue();
                q.busy -= 1;
                for i in subs {
                    q.turn += 1;
                    let turn = q.turn;
                    q.heap.push(Reverse((late, turn, place.clone(), i)));
                }
                self.more.notify_all();
            } else if q.busy == 0 {
                break;
            } else {
                q = self.more.wait(q).unwrap_or_else(PoisonError::into_inner);
            }
        }
        self.leave(q);
    }
    /// Lists one folder and puts it in the tree. Gives the indexes of the folders inside it that are to be read.
    fn read(&self, place: &[u32], buf: &mut [u64]) -> Vec<u32> {
        let Some(base) = self.base.get() else { return vec![] };
        let above: Vec<&Node> = (0..place.len()).filter_map(|n| self.root.follow(&place[..n])).collect();
        let Some(me) = self.root.follow(place) else { return vec![] };
        let (mut path, mut segs) = (base.path.clone(), segments(&self.root.name));
        for n in above.iter().copied().chain([me]).skip(1) {
            if !path.ends_with('\\') {
                path.push('\\');
            }
            path += &n.name;
            segs.push(n.name.to_lowercase());
        }
        let (mut list, mut subs) = (vec![], vec![]);
        let (mut files, mut dirs, mut bytes, mut cloud) = (0, 0, 0, 0);
        let r = if place.len() > DEEP { Err(std::io::ErrorKind::InvalidInput.into()) } else {
            listing(&path, base.seen.is_some(), buf, &mut |e| {
                let dir = e.attr & FOLDER != 0;
                // every folder names itself and the one above; a link to a folder is counted where that really is
                if e.name == "." || e.name == ".." || dir && e.attr & REPARSE != 0 && e.tag & 0x2000_0000 != 0 {
                    return;
                }
                let away = if e.attr & AWAY != 0 { CLOUD } else { 0 };
                cloud |= away;
                let mut state = away;
                let mut size = 0;
                let kids = OnceLock::new();
                if dir {
                    state |= DIR;
                    dirs += 1;
                    if away == 0 {
                        subs.push(list.len() as u32);
                    } else {
                        let _ = kids.set(Kids::new(vec![], 0, 0, 0));
                    }
                } else {
                    files += 1;
                    if base.seen.as_ref().is_some_and(|s| s.again(e.id)) {
                        state |= TWIN;
                    } else if e.alloc > 0 || e.len == 0 || e.attr & (SPARSE | REPARSE | AWAY) != 0 {
                        size = e.alloc;
                    } else {
                        // some file systems do not say how much room a file takes; NTFS does, but for the ones it packs
                        size = base.seen.as_ref().and_then(|_| packed(&path, &e.name)).unwrap_or(e.len);
                    }
                    bytes += size;
                }
                segs.push(e.name.to_lowercase());
                let kind = kind(&segs, &e.name, dir);
                segs.pop();
                list.push(Node { name: e.name.into(), size: AtomicU64::new(size), kids, times: e.times, attr: e.attr, id: e.id, kind, state: AtomicU8::new(state) });
            })
        };
        let mut state = cloud;
        if let Err(e) = r {
            // one that is gone meanwhile was not refused: temporary folders come and go
            if e.kind() != std::io::ErrorKind::NotFound {
                state |= DENIED;
                self.denied.fetch_add(1, Relaxed);
            }
            // a drive that was pulled out in the middle: what was read until then is not all of it
            if let Some(e) = if place.is_empty() { Some(e) } else { open(&base.path).err().filter(|e| e.kind() == std::io::ErrorKind::NotFound) } {
                let _ = self.fail.set(e);
            }
        }
        me.state.fetch_or(state, Relaxed);
        me.size.fetch_add(bytes, Relaxed);
        for n in &above {
            n.size.fetch_add(bytes, Relaxed);
            n.state.fetch_or(cloud, Relaxed);
            if let Some(k) = n.kids.get() {
                k.files.fetch_add(files, Relaxed);
                k.dirs.fetch_add(dirs, Relaxed);
            }
        }
        let _ = me.kids.set(Kids::new(list, files, dirs, subs.len()));
        if subs.is_empty() {
            // the folder above may have been waiting only for this one, and the one above it only for that
            above.iter().rev().take_while(|n| n.kids.get().is_some_and(|k| k.open.fetch_sub(1, Relaxed) == 1)).count();
        }
        subs
    }
}

fn kind(segs: &[String], name: &str, dir: bool) -> u8 {
    (category(segs, dir) << 4 | class_of(name)) as u8
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::vault::tests::Dir;
    use std::fs;
    use std::time::Duration;

    pub fn wait(s: &Scan) {
        let t = Instant::now();
        while s.live.load(Relaxed) {
            assert!(t.elapsed() < Duration::from_secs(60), "the reading does not end");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    pub fn read(p: &Path) -> Arc<Scan> {
        let s = Scan::start(p, || {});
        wait(&s);
        s
    }
    /// A tree out of nothing, for the plan and the filter.
    pub fn file(name: &str, size: u64) -> Node {
        Node { name: name.into(), size: size.into(), kids: OnceLock::new(), times: [0; 3], attr: 0x20, id: 0, kind: class_of(name) as u8 | 7 << 4, state: AtomicU8::new(0) }
    }
    pub fn folder(name: &str, list: Vec<Node>) -> Node {
        Node { state: DIR.into(), attr: FOLDER, ..file(name, 0) }.with(list)
    }

    #[test]
    fn a_node_is_small() {
        assert_eq!(size_of::<Node>(), 64);
    }
    #[test]
    fn sizes_add_up_and_follow_what_leaves() {
        let d = Dir::new("scan");
        fs::create_dir_all(d.0.join("a/b")).unwrap();
        fs::create_dir_all(d.0.join("empty")).unwrap();
        fs::write(d.0.join("big"), vec![7u8; 50_000]).unwrap();
        for i in 0..3 {
            fs::write(d.0.join(format!("a/b/{i}")), vec![7u8; 9_000]).unwrap();
        }
        let s = read(&d.0);
        let n = &s.root;
        // room on the disk: whole clusters, so never less than the length
        assert!((77_000..77_000 + 4 * 65_536).contains(&n.size()), "{}", n.size());
        assert_eq!((n.files(), n.dirs(), n.done(), s.denied.load(Relaxed), s.fail.get().is_some(), s.room.get()), (4, 3, true, 0, false, Some(&(0, 0))));
        let (a, big) = (n.at(&["a"]).unwrap().size(), n.at(&["big"]).unwrap());
        assert_eq!(a + big.size(), n.size());
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
        assert!(big.times.iter().all(|t| now - u64::from(*t) < 100));
        let one = ["a", "b", "1"];
        assert_eq!(real(n, &one), d.0.join("a\\b\\1"));
        let size = n.at(&one).unwrap().size();
        assert_eq!((n.forget(&one), n.forget(&one), n.forget::<&str>(&[])), (Some(size), None, None));
        assert_eq!((n.at(&["a"]).unwrap().size(), n.at(&["a"]).unwrap().files(), n.size(), n.files()), (a - size, 2, a - size + big.size(), 3));
        let mut all = vec![];
        n.each(&d.0, &mut |dir, f| all.push(dir.join(&*f.name)));
        assert!(all.len() == 3 && all.contains(&d.0.join("a\\b\\0")));
        assert_eq!((n.forget(&["a"]), n.files(), n.dirs(), n.size()), (Some(a - size), 1, 1, big.size()));
    }
    #[test]
    fn links_are_counted_once() {
        let d = Dir::new("scanlinks");
        let out = Dir::new("scanlinksout");
        fs::create_dir_all(d.0.join("one")).unwrap();
        fs::create_dir_all(d.0.join("two")).unwrap();
        fs::write(out.0.join("far"), vec![7u8; 90_000]).unwrap();
        fs::write(d.0.join("one/x"), vec![7u8; 40_000]).unwrap();
        // both names in folders of the same level: which one is found first does not matter
        fs::hard_link(d.0.join("one/x"), d.0.join("two/x")).unwrap();
        // a junction, which needs no rights; `mklink` writes one and leaves the folder it points to alone
        let j = std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/J"]).arg(d.0.join("jump")).arg(&out.0).output().unwrap();
        assert!(j.status.success(), "{}", String::from_utf8_lossy(&j.stderr));
        let s = read(&d.0);
        let n = &s.root;
        assert!(n.at(&["jump"]).is_none(), "the junction is not followed and not shown");
        let (a, b) = (n.at(&["one", "x"]).unwrap(), n.at(&["two", "x"]).unwrap());
        if Base::of(&n.name).seen.is_none() {
            return eprintln!("not NTFS: hard links count for each name");
        }
        assert!(a.twin() != b.twin() && (40_000..100_000).contains(&n.size()), "{} {} {}", a.size(), b.size(), n.size());
        // the name that counted leaves: the file is still there under the other one
        let (first, other) = if b.twin() { ("one", "two") } else { ("two", "one") };
        let all = n.size();
        assert_eq!(n.forget(&[first]), Some(0));
        assert_eq!((n.size(), n.at(&[other]).unwrap().size(), n.at(&[other, "x"]).unwrap().twin()), (all, all, false));
        assert_eq!((n.forget(&[other, "x"]), n.size()), (Some(all), 0));
        // the root itself may be a link: it was chosen
        assert_eq!(read(&d.0.join("jump")).root.files(), 1);
        fs::remove_dir(d.0.join("jump")).unwrap();
        assert!(out.0.join("far").exists());
    }
    /// What is only in the cloud is shown and never asked for. The mark is one that programs may put on their own files too.
    #[test]
    fn what_is_in_the_cloud_stays_there() {
        use windows::Win32::Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, SetFileAttributesW};
        let d = Dir::new("scancloud");
        fs::create_dir_all(d.0.join("far/in")).unwrap();
        fs::create_dir_all(d.0.join("near")).unwrap();
        for f in ["far/in/a", "near/b", "near/c"] {
            fs::write(d.0.join(f), vec![7u8; 20_000]).unwrap();
        }
        for (f, attr) in [("far", FOLDER | 0x1000), ("near/b", 0x20 | 0x1000)] {
            // SAFETY: only reads the text.
            unsafe { SetFileAttributesW(&HSTRING::from(d.0.join(f).as_path()), FILE_FLAGS_AND_ATTRIBUTES(attr)) }.unwrap();
        }
        let s = read(&d.0);
        let n = &s.root;
        let far = n.at(&["far"]).unwrap();
        assert!(far.cloud() && far.done() && far.dir() && far.list().is_empty(), "the folder is there and was not listed");
        let cloud = |l: &[&str]| n.at(l).unwrap().cloud();
        assert_eq!((cloud(&["near", "b"]), cloud(&["near", "c"]), cloud(&["near"]), n.cloud(), n.files(), n.dirs(), n.done(), s.denied.load(Relaxed)), (true, false, true, true, 2, 2, true, 0));
        // marks that only the cloud itself can put: each of them is enough
        assert!([0x1000, 0x4_0000, 0x40_0000].iter().all(|a| AWAY & a != 0));
    }
    #[test]
    fn files_that_windows_packs_count_what_they_take() {
        let d = Dir::new("scanpacked");
        fs::write(d.0.join("full"), vec![7u8; 900_000]).unwrap();
        fs::write(d.0.join("packed"), vec![7u8; 900_000]).unwrap();
        let r = std::process::Command::new("compact").args(["/c", "/exe:xpress4k"]).arg(d.0.join("packed")).output().unwrap();
        let s = read(&d.0);
        let size = |f: &str| s.root.at(&[f]).unwrap().size();
        assert!(size("full") >= 900_000);
        if !r.status.success() || Base::of(&s.root.name).seen.is_none() {
            return eprintln!("this drive does not pack files");
        }
        assert!((1..300_000).contains(&size("packed")), "{}", size("packed"));
        assert_eq!((s.root.size(), packed(&s.root.name, "nothing here")), (size("full") + size("packed"), None));
    }
    #[test]
    fn a_pause_keeps_what_is_to_come() {
        let d = Dir::new("scanpause");
        for i in 0..300 {
            fs::create_dir_all(d.0.join(format!("d{i}/in"))).unwrap();
            fs::write(d.0.join(format!("d{i}/in/f")), b"x").unwrap();
        }
        let s = Scan::start(&d.0, || {});
        s.pause();
        wait(&s);
        assert!(!s.reading());
        let early = s.root.files();
        // the pause may only have come at the end, on a fast PC
        assert!(early < 300 || s.root.done(), "{early}");
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(s.root.files(), early, "nothing moves while it is paused");
        for _ in 0..5 {
            s.go();
            s.pause();
        }
        s.go();
        wait(&s);
        assert_eq!((s.root.files(), s.root.dirs(), s.root.done()), (300, 600, true));
        let q = s.queue();
        assert_eq!((q.heap.len(), q.busy, q.alive), (0, 0, 0));
        drop(q);
        s.go();
        assert!(!s.live.load(Relaxed), "nothing left to read");
    }
    #[test]
    fn a_whole_drive_says_how_much_it_has() {
        let s = Scan::start(Path::new("C:\\"), || {});
        while s.room.get().is_none() {
            std::thread::sleep(Duration::from_millis(1));
        }
        s.pause();
        assert!(s.room.get().is_some_and(|r| r.0 > 0 && r.1 > 0));
        wait(&s);
    }
    #[test]
    fn a_place_that_cannot_be_read_says_why() {
        let gone = |s: &Scan| s.fail.get().is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound);
        let s = read(Path::new(r"C:\dh-no-such-folder"));
        assert!(gone(&s) && s.root.files() == 0 && s.root.done());
        // one that goes away in the middle is not a place that was read
        let d = Dir::new("scangone");
        for i in 0..50 {
            fs::create_dir_all(d.0.join(format!("whole/{i}/in"))).unwrap();
        }
        let s = Scan::start(&d.0.join("whole"), || {});
        s.pause();
        wait(&s);
        let early = s.root.done(); // the pause may only have come at the end, on a fast PC
        fs::remove_dir_all(d.0.join("whole")).unwrap();
        s.go();
        wait(&s);
        assert!(early || gone(&s));
        // one folder less in a place that is still there is nothing special
        fs::create_dir_all(d.0.join("rest/a/b")).unwrap();
        assert!(read(&d.0.join("rest")).fail.get().is_none());
    }
    #[test]
    fn names_that_other_programs_cannot_open() {
        let d = Dir::new("scannames");
        let odd = PathBuf::from(exact(&d.0.to_string_lossy()));
        fs::create_dir(odd.join("ends.")).unwrap();
        fs::write(odd.join("ends.").join("nul"), vec![7u8; 5000]).unwrap();
        let s = read(&d.0);
        let ok = (s.root.files(), s.denied.load(Relaxed));
        fs::remove_dir_all(odd.join("ends.")).unwrap();
        assert_eq!(ok, (1, 0));
        assert_eq!((exact(r"\\nas\a"), exact(r"D:\x"), exact(r"\\?\D:\x")), (r"\\?\UNC\nas\a".into(), r"\\?\D:\x".into(), r"\\?\D:\x".into()));
    }
    /// One record of a listing, as Windows writes it.
    fn record(name: &str, ids: bool, next: bool, attr: u32, len: u64, alloc: u64) -> Vec<u8> {
        let mut r = vec![0u8; if ids { 88 } else { 68 }];
        let text: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let time = (1_700_000_000u64 + 11_644_473_600) * 10_000_000;
        for (at, v) in [(8, time), (16, time + 10_000_000), (24, time + 20_000_000), (40, len), (48, alloc)] {
            r[at..at + 8].copy_from_slice(&v.to_le_bytes());
        }
        r[56..60].copy_from_slice(&attr.to_le_bytes());
        r[60..64].copy_from_slice(&(text.len() as u32).to_le_bytes());
        let tag = if ids { 68 } else { 64 };
        r[tag..tag + 4].copy_from_slice(&0xA000_000Cu32.to_le_bytes());
        if ids {
            r[72..76].copy_from_slice(&77u32.to_le_bytes());
        }
        r.extend(text);
        r.resize(r.len().next_multiple_of(8), 0);
        let size = r.len() as u32;
        r[..4].copy_from_slice(&if next { size } else { 0 }.to_le_bytes());
        r
    }
    #[test]
    fn records_of_windows() {
        for ids in [true, false] {
            let b = [record("ção.txt", ids, true, 0x20, 5, 4096), record("pasta", ids, false, 0x410, 0, 0)].concat();
            let mut got = vec![];
            records(&b, ids, &mut |e| got.push(e));
            assert_eq!(got.len(), 2);
            assert_eq!((got[0].name.as_str(), got[0].len, got[0].alloc, got[0].times, got[0].id), ("ção.txt", 5, 4096, [1_700_000_002, 1_700_000_000, 1_700_000_001], if ids { 77 } else { 0 }));
            assert_eq!((got[1].name.as_str(), got[1].attr, got[1].tag), ("pasta", 0x410, 0xA000_000C));
            // cut anywhere, it ends without a panic
            for n in 0..b.len() {
                records(&b[..n], ids, &mut |_| {});
            }
        }
    }
    /// Three folders with large files and one with thousands of small folders: the large ones are known long before the end.
    #[test]
    fn what_fills_the_map_comes_first() {
        let d = Dir::new("scanorder");
        for i in 0..600 {
            fs::create_dir_all(d.0.join(format!("0swamp/{i}"))).unwrap();
        }
        for n in ["x", "y", "z"] {
            fs::create_dir_all(d.0.join(format!("{n}/deep/er"))).unwrap();
        }
        let s = Scan::start(&d.0, || {});
        s.pause();
        wait(&s);
        // the same queue, one folder at a time
        let mut buf = vec![0u64; 8192];
        let mut order = vec![];
        loop {
            let Some(Reverse((late, _, dir, i))) = s.queue().heap.pop() else { break };
            let place: Arc<[u32]> = if i == ROOT { dir } else { dir.iter().copied().chain([i]).collect() };
            order.push(s.root.follow(&place).unwrap().name.to_string());
            let subs = s.read(&place, &mut buf);
            let late = late + 16 + subs.len() as u32;
            for (n, i) in subs.into_iter().enumerate() {
                s.queue().heap.push(Reverse((late, n as u32, place.clone(), i)));
            }
        }
        let last = order.iter().rposition(|n| n == "er").unwrap_or(0);
        assert!(last < 20, "{last} of {}", order.len());
        assert!(s.root.done());
    }
    #[test]
    fn records_already_counted() {
        let s = Seen::new();
        for id in [0, 5, 63, 64, 0xf_ffff, 0x10_0000, u32::MAX] {
            assert_eq!((s.again(id), s.again(id)), (false, true), "{id}");
        }
    }
}
