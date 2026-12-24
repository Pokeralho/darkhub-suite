//! Folder sizes. Reads the directory listing only (no file is opened) and never follows links or junctions.
use rayon::prelude::*;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

const REPARSE: u32 = 0x400;
/// The content is only in the cloud: offline, or downloaded when read.
const CLOUD: u32 = 0x1000 | 0x40_0000;

/// A file or folder. Kept small on purpose: a system drive has more than a million of them.
#[derive(Debug, Clone, Default)]
pub struct Node {
    pub name: Box<str>,
    pub size: u64,
    /// Files inside; 1 for a file.
    pub files: u32,
    pub attr: u32,
    /// Modified, created and accessed, in seconds since 1970; 0 is unknown.
    pub times: [u32; 3],
    pub dir: bool,
    /// 0 none, 1 to 4 a colour of the user.
    pub tag: u8,
    /// Is, or has inside, a file whose content is only in the cloud.
    pub cloud: bool,
    pub children: Vec<Node>,
}

#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub bytes: AtomicU64,
    pub denied: AtomicU64,
    pub cancel: AtomicBool,
}

fn node(name: String, m: &std::fs::Metadata) -> Node {
    // 100 ns steps since 1601
    let secs = |t: u64| u32::try_from((t / 10_000_000).saturating_sub(11_644_473_600)).unwrap_or(0);
    Node { name: name.into(), attr: m.file_attributes(), times: [m.last_write_time(), m.creation_time(), m.last_access_time()].map(secs), dir: m.is_dir(), ..Default::default() }
}

/// The name of the first node is the whole path.
pub fn scan(path: &Path, p: &Progress) -> Node {
    let name = path.to_string_lossy().into_owned();
    let mut n = std::fs::metadata(path).map_or_else(|_| Node { name: name.clone().into(), dir: true, ..Default::default() }, |m| node(name.clone(), &m));
    fill(&mut n, path, p);
    n
}

fn fill(n: &mut Node, path: &Path, p: &Progress) {
    if p.cancel.load(Relaxed) {
        return;
    }
    let Ok(rd) = std::fs::read_dir(path) else {
        p.denied.fetch_add(1, Relaxed);
        return;
    };
    let (mut files, mut bytes) = (0, 0);
    for e in rd.flatten() {
        let Ok(m) = e.metadata() else { continue }; // on Windows this comes with the listing
        if m.file_attributes() & REPARSE != 0 && m.file_attributes() & 0x10 != 0 {
            continue; // a link to a folder: its content is counted where it really is
        }
        let mut c = node(e.file_name().to_string_lossy().into_owned(), &m);
        if !c.dir {
            (c.cloud, c.files) = (m.file_attributes() & CLOUD != 0, 1);
            c.size = if c.cloud { 0 } else { m.len() }; // it takes no room on this disk
            files += 1;
            bytes += c.size;
        }
        n.children.push(c);
    }
    p.files.fetch_add(files, Relaxed);
    p.bytes.fetch_add(bytes, Relaxed);
    n.children.par_iter_mut().filter(|c| c.dir).for_each(|c| {
        let d = path.join(&*c.name);
        fill(c, &d, p);
    });
    n.children.shrink_to_fit();
    n.add_up();
}

impl Node {
    pub fn add_up(&mut self) {
        self.children.sort_unstable_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
        self.size = self.children.iter().map(|c| c.size).sum();
        self.cloud = self.children.iter().any(|c| c.cloud);
        self.files = self.children.iter().map(|c| c.files).sum();
    }
    pub fn at<S: AsRef<str>>(&self, path: &[S]) -> Option<&Node> {
        path.iter().try_fold(self, |n, s| n.children.iter().find(|c| *c.name == *s.as_ref()))
    }
    pub fn at_mut<S: AsRef<str>>(&mut self, path: &[S]) -> Option<&mut Node> {
        path.iter().try_fold(self, |n, s| n.children.iter_mut().find(|c| *c.name == *s.as_ref()))
    }
    /// The coloured items, with their names from here.
    pub fn tags(&self, path: &mut Vec<String>, out: &mut Vec<(Vec<String>, u8)>) {
        for c in self.children.iter().filter(|c| c.dir || c.tag > 0) {
            path.push(c.name.to_string());
            if c.tag > 0 {
                out.push((path.clone(), c.tag));
            }
            c.tags(path, out);
            path.pop();
        }
    }
    /// Takes an item out of the map and corrects the sizes above it.
    pub fn forget<S: AsRef<str>>(&mut self, path: &[S]) -> bool {
        let Some((first, rest)) = path.split_first() else { return false };
        let Some(i) = self.children.iter().position(|c| *c.name == *first.as_ref()) else { return false };
        let done = if rest.is_empty() { self.children.swap_remove(i); true } else { self.children[i].forget(rest) };
        self.add_up();
        done
    }
    /// Every file below, with its folder.
    pub fn each<'a>(&'a self, dir: &Path, f: &mut impl FnMut(&Path, &'a Node)) {
        for c in &self.children {
            if c.dir { c.each(&dir.join(&*c.name), f) } else { f(dir, c) }
        }
    }
}

/// The path on the disk of an item of the tree.
pub fn real<S: AsRef<str>>(root: &Node, path: &[S]) -> PathBuf {
    path.iter().fold(PathBuf::from(&*root.name), |p, s| p.join(s.as_ref()))
}

/// Squarified treemap: rectangles for `sizes` (largest first) inside x, y, w, h.
pub fn squarify(sizes: &[f64], (mut x, mut y, mut w, mut h): (f32, f32, f32, f32)) -> Vec<(f32, f32, f32, f32)> {
    let total: f64 = sizes.iter().sum();
    let mut out = Vec::with_capacity(sizes.len());
    if total <= 0.0 || w <= 0.0 || h <= 0.0 {
        return vec![(x, y, 0.0, 0.0); sizes.len()];
    }
    let scale = f64::from(w) * f64::from(h) / total;
    let mut i = 0;
    while i < sizes.len() {
        let side = f64::from(w.min(h)).max(0.001);
        let worst = |sum: f64, max: f64, min: f64| (side * side * max / (sum * sum)).max(sum * sum / (side * side * min.max(1e-9)));
        let max = sizes[i] * scale;
        let (mut sum, mut n) = (max, 1);
        while i + n < sizes.len() {
            let a = sizes[i + n] * scale;
            if worst(sum + a, max, a) > worst(sum, max, sizes[i + n - 1] * scale) {
                break;
            }
            sum += a;
            n += 1;
        }
        let thick = (sum / side) as f32;
        let mut at = 0.0f32;
        for s in &sizes[i..i + n] {
            let len = if sum > 0.0 { (s * scale / sum * side) as f32 } else { 0.0 };
            out.push(if w >= h { (x, y + at, thick, len) } else { (x + at, y, len, thick) });
            at += len;
        }
        if w >= h {
            x += thick;
            w = (w - thick).max(0.0);
        } else {
            y += thick;
            h = (h - thick).max(0.0);
        }
        i += n;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::tests::Dir;

    #[test]
    fn sizes_add_up_and_follow_changes() {
        let d = Dir::new("scan");
        std::fs::create_dir_all(d.0.join("a/b")).unwrap();
        std::fs::write(d.0.join("big"), [0u8; 5000]).unwrap();
        for i in 0..3 {
            std::fs::write(d.0.join(format!("a/b/{i}")), [0u8; 10]).unwrap();
        }
        let p = Progress::default();
        let mut n = scan(&d.0, &p);
        assert_eq!((n.size, n.files, p.files.load(Relaxed), p.bytes.load(Relaxed)), (5030, 4, 4, 5030));
        assert_eq!((&*n.children[0].name, &*n.children[1].name), ("big", "a"));
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
        assert!(now - u64::from(n.children[0].times[0]) < 100);
        let one = ["a", "b", "1"];
        assert_eq!((real(&n, &one), n.at(&one).unwrap().size), (d.0.join("a\\b\\1"), 10));
        n.at_mut(&one).unwrap().tag = 2;
        let mut tags = vec![];
        n.tags(&mut vec![], &mut tags);
        assert_eq!(tags, [(one.map(String::from).to_vec(), 2)]);
        n.at_mut(&one).unwrap().cloud = true;
        n.children.iter_mut().for_each(|c| if c.dir { c.children[0].add_up(); c.add_up() });
        n.add_up();
        assert!(n.cloud);
        assert!(n.forget(&one) && !n.forget(&one));
        assert!(!n.cloud);
        assert_eq!((n.size, n.files, n.at(&["a"]).unwrap().size), (5020, 3, 20));
        let mut all = vec![];
        n.each(&d.0, &mut |dir, f| all.push(dir.join(&*f.name)));
        assert!(all.len() == 3 && all.contains(&d.0.join("a\\b\\0")));
    }
    #[test]
    fn treemap_fills_the_area_without_overlap() {
        let s = [60.0, 30.0, 20.0, 10.0, 5.0, 1.0];
        let r = squarify(&s, (0.0, 0.0, 300.0, 200.0));
        let area: f32 = r.iter().map(|r| r.2 * r.3).sum();
        assert!((area - 60000.0).abs() < 5.0, "{area}");
        for (i, a) in r.iter().enumerate() {
            assert!(a.0 >= -0.01 && a.0 + a.2 <= 300.1 && a.1 + a.3 <= 200.1);
            for b in &r[i + 1..] {
                let ox = (a.0 + a.2).min(b.0 + b.2) - a.0.max(b.0);
                let oy = (a.1 + a.3).min(b.1 + b.3) - a.1.max(b.1);
                assert!(ox < 0.1 || oy < 0.1);
            }
        }
        assert_eq!(squarify(&[0.0], (0.0, 0.0, 10.0, 10.0)).len(), 1);
    }
}
