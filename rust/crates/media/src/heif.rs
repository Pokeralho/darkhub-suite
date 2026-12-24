//! HEIC/AVIF container: finds the picture, its tiles and its transparency, and hands the coded frames to ffmpeg.
//! The ffmpeg that ships with the app decodes HEVC and AV1 but not these containers when the photo is split in tiles, as every iPhone does.
use std::collections::HashMap;

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Codec {
    Hevc,
    Av1,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Turn {
    /// Quarter turns counter-clockwise.
    Rotate(u8),
    TopBottom,
    LeftRight,
}
#[derive(Debug)]
pub struct Plane {
    pub codec: Codec,
    /// One coded frame per tile, ready for ffmpeg's raw `hevc` or `obu` reader.
    pub stream: Vec<u8>,
    pub cols: u32,
    pub rows: u32,
    pub width: u32,
    pub height: u32,
}
#[derive(Debug)]
pub struct Heif {
    pub main: Plane,
    pub alpha: Option<Plane>,
    pub turns: Vec<Turn>,
    pub icc: Option<Vec<u8>>,
    /// (matrix, full range) when the container says so.
    pub yuv: Option<(u16, bool)>,
}

struct Rd<'a>(&'a [u8]);
impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    /// Big-endian number of 0 to 8 bytes.
    fn n(&mut self, bytes: usize) -> Option<u64> {
        Some(self.take(bytes)?.iter().fold(0, |a, b| a << 8 | u64::from(*b)))
    }
    fn next_box(&mut self) -> Option<([u8; 4], &'a [u8])> {
        let size = self.n(4)?;
        let kind = self.take(4)?.try_into().ok()?;
        let body = match size {
            0 => self.0.len(),
            1 => usize::try_from(self.n(8)?).ok()?.checked_sub(16)?,
            s => usize::try_from(s).ok()?.checked_sub(8)?,
        };
        Some((kind, self.take(body)?))
    }
}
fn boxes(b: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    let mut r = Rd(b);
    std::iter::from_fn(move || r.next_box())
}

struct Meta<'a> {
    file: &'a [u8],
    idat: &'a [u8],
    kinds: HashMap<u64, [u8; 4]>,
    places: HashMap<u64, (u64, Vec<(u64, u64)>)>,
    refs: Vec<([u8; 4], u64, Vec<u64>)>,
    props: Vec<([u8; 4], &'a [u8])>,
    links: HashMap<u64, Vec<usize>>,
}

impl<'a> Meta<'a> {
    fn data(&self, id: u64) -> Option<Vec<u8>> {
        let (method, parts) = self.places.get(&id)?;
        let from = if *method == 1 { self.idat } else { self.file };
        let mut v = vec![];
        for (at, len) in parts {
            let at = usize::try_from(*at).ok()?;
            let end = if *len == 0 { from.len() } else { at.checked_add(usize::try_from(*len).ok()?)? };
            v.extend_from_slice(from.get(at..end)?);
            // overlapping extents must not multiply a small file
            if v.len() > self.file.len() {
                return None;
            }
        }
        Some(v)
    }
    fn props(&self, id: u64) -> impl Iterator<Item = &([u8; 4], &'a [u8])> {
        self.links.get(&id).into_iter().flatten().filter_map(|i| self.props.get(i.checked_sub(1)?))
    }
    fn prop(&self, id: u64, kind: &[u8; 4]) -> Option<&'a [u8]> {
        self.props(id).find(|p| p.0 == *kind).map(|p| p.1)
    }
    fn size(&self, id: u64) -> Option<(u32, u32)> {
        let mut r = Rd(self.prop(id, b"ispe")?.get(4..)?);
        Some((r.n(4)? as u32, r.n(4)? as u32))
    }
    fn plane(&self, id: u64) -> Option<Plane> {
        let (tiles, cols, rows, (width, height)) = if self.kinds.get(&id)? == b"grid" {
            let d = self.data(id)?;
            let mut r = Rd(d.get(1..)?);
            let wide = if r.n(1)? & 1 == 1 { 4 } else { 2 };
            let (rows, cols) = (r.n(1)? as u32 + 1, r.n(1)? as u32 + 1);
            let size = (r.n(wide)? as u32, r.n(wide)? as u32);
            let tiles = &self.refs.iter().find(|x| x.0 == *b"dimg" && x.1 == id)?.2;
            (tiles.clone(), cols, rows, size)
        } else {
            (vec![id], 1, 1, self.size(id)?)
        };
        if tiles.len() != (cols * rows) as usize {
            return None;
        }
        let first = *self.kinds.get(&tiles[0])?;
        let codec = match &first {
            b"hvc1" => Codec::Hevc,
            b"av01" => Codec::Av1,
            _ => return None,
        };
        let mut stream = vec![];
        for t in tiles {
            if self.kinds.get(&t) != Some(&first) {
                return None;
            }
            let d = self.data(t)?;
            match codec {
                Codec::Av1 => {
                    stream.extend_from_slice(&[0x12, 0]); // temporal delimiter: one frame per tile
                    stream.extend(d);
                }
                Codec::Hevc => hevc(self.prop(t, b"hvcC")?, &d, &mut stream)?,
            }
        }
        Some(Plane { codec, stream, cols, rows, width, height })
    }
}

/// Parameter sets and slices with start codes instead of lengths.
fn hevc(config: &[u8], data: &[u8], out: &mut Vec<u8>) -> Option<()> {
    let mut r = Rd(config.get(21..)?);
    let len = (r.n(1)? & 3) as usize + 1;
    for _ in 0..r.n(1)? {
        r.n(1)?;
        for _ in 0..r.n(2)? {
            let n = r.n(2)? as usize;
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(r.take(n)?);
        }
    }
    let mut r = Rd(data);
    while !r.0.is_empty() {
        let n = r.n(len)? as usize;
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(r.take(n)?);
    }
    Some(())
}

pub fn parse(file: &[u8]) -> Option<Heif> {
    let meta = boxes(file).find(|b| b.0 == *b"meta")?.1.get(4..)?;
    let mut m = Meta { file, idat: &[], kinds: HashMap::new(), places: HashMap::new(), refs: vec![], props: vec![], links: HashMap::new() };
    let mut primary = None;
    for (kind, b) in boxes(meta) {
        let v = *b.first().unwrap_or(&0);
        let mut r = Rd(b.get(4..).unwrap_or(&[]));
        match &kind {
            b"idat" => m.idat = b,
            b"pitm" => primary = r.n(if v == 0 { 2 } else { 4 }),
            b"iinf" => {
                r.n(if v == 0 { 2 } else { 4 })?;
                for (_, e) in boxes(r.0).filter(|x| x.0 == *b"infe") {
                    let mut i = Rd(e.get(4..)?);
                    let id = i.n(if e[0] >= 3 { 4 } else { 2 })?;
                    i.n(2)?;
                    m.kinds.insert(id, i.take(4)?.try_into().ok()?);
                }
            }
            b"iloc" => {
                let (a, c) = (r.n(1)? as usize, r.n(1)? as usize);
                let (off, len, base, index) = (a >> 4, a & 15, c >> 4, if v > 0 { c & 15 } else { 0 });
                for _ in 0..r.n(if v < 2 { 2 } else { 4 })? {
                    let id = r.n(if v < 2 { 2 } else { 4 })?;
                    let method = if v > 0 { r.n(2)? & 15 } else { 0 };
                    r.n(2)?;
                    let start = r.n(base)?;
                    let mut parts = vec![];
                    for _ in 0..r.n(2)? {
                        r.n(index)?;
                        parts.push((start.checked_add(r.n(off)?)?, r.n(len)?));
                    }
                    m.places.insert(id, (method, parts));
                }
            }
            b"iref" => {
                let w = if v == 0 { 2 } else { 4 };
                for (k, e) in boxes(r.0) {
                    let mut e = Rd(e);
                    let from = e.n(w)?;
                    let to = (0..e.n(2)?).map(|_| e.n(w)).collect::<Option<_>>()?;
                    m.refs.push((k, from, to));
                }
            }
            b"iprp" => {
                for (k, p) in boxes(b) {
                    if k == *b"ipco" {
                        m.props = boxes(p).collect();
                    } else if k == *b"ipma" {
                        let (v, wide) = (*p.first()?, p.get(3)? & 1 == 1);
                        let mut r = Rd(&p[4..]);
                        for _ in 0..r.n(4)? {
                            let id = r.n(if v == 0 { 2 } else { 4 })?;
                            let list = (0..r.n(1)?).map(|_| r.n(if wide { 2 } else { 1 }).map(|x| (x & if wide { 0x7fff } else { 0x7f }) as usize)).collect::<Option<_>>()?;
                            m.links.insert(id, list);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let id = primary?;
    let main = m.plane(id)?;
    let alpha = m.refs.iter().filter(|r| r.0 == *b"auxl" && r.2.contains(&id)).find(|r| m.prop(r.1, b"auxC").is_some_and(|a| a.windows(5).any(|w| w == b"alpha") || a.windows(8).any(|w| w == b"auxid:1\0"))).and_then(|r| m.plane(r.1));
    let turns = m.props(id).filter_map(|(k, b)| match k {
        b"irot" => Some(Turn::Rotate(b.first()? & 3)),
        b"imir" => Some(if b.first()? & 1 == 0 { Turn::TopBottom } else { Turn::LeftRight }),
        _ => None,
    }).collect();
    let (mut icc, mut yuv) = (None, None);
    for (_, b) in m.props(id).filter(|p| p.0 == *b"colr") {
        match b.get(..4) {
            Some(b"prof" | b"rICC") => icc = Some(b[4..].to_vec()),
            Some(b"nclx") if b.len() >= 11 => yuv = Some((u16::from_be_bytes([b[8], b[9]]), b[10] & 0x80 != 0)),
            _ => {}
        }
    }
    Some(Heif { main, alpha, turns, icc, yuv })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn broken_containers_never_panic() {
        assert!(parse(b"").is_none());
        let mut x: Vec<u8> = b"\0\0\0\x20ftypheic\0\0\0\0mif1heic\0\0\0\0\0\0\0\0".to_vec();
        for i in 0..4000u32 {
            x.push((i.wrapping_mul(2_654_435_761) >> 24) as u8);
        }
        x.splice(32..32, *b"\0\0\x02\0meta\0\0\0\0\0\0\0\x0epitm\0\0\0\0\0\x01\0\0\0\x40iloc\x01\0\0\0\x44\x40\xff\xff");
        assert!(parse(&x).is_none());
    }

    fn boxed(kind: &[u8; 4], full: bool, body: &[u8]) -> Vec<u8> {
        let mut v = (body.len() as u32 + if full { 12 } else { 8 }).to_be_bytes().to_vec();
        v.extend(kind);
        v.extend(vec![0; if full { 4 } else { 0 }]);
        v.extend(body);
        v
    }
    /// A photo of 100x60 in 2x1 tiles of 64x64, turned a quarter, as phones write them.
    #[test]
    fn tiles_come_together() {
        let no = std::sync::atomic::AtomicBool::new(false);
        let tile = |colour: &str| {
            let mut c = dh_core::proc::hidden(crate::tool::ffmpeg().unwrap());
            c.args(["-loglevel", "error", "-f", "lavfi", "-i", &format!("color={colour}:s=64x64,format=yuv420p"), "-frames:v", "1", "-c:v", "libaom-av1", "-still-picture", "1", "-crf", "20", "-b:v", "0", "-f", "obu", "pipe:1"]);
            let o = crate::tool::run(c, vec![], std::time::Duration::from_secs(60), &no).unwrap();
            assert!(o.ok(), "{}", o.why());
            o.stdout[2..].to_vec() // without the delimiter, as in the container
        };
        let (a, b) = (tile("red"), tile("blue"));
        let grid = [0, 0, 0, 1, 0, 100, 0, 60];
        let infe = |id: u8, k: &[u8]| {
            let mut b = boxed(b"infe", true, &[&[0, id, 0, 0], k, &[0]].concat());
            b[8] = 2;
            b
        };
        let ispe = |w: u8, h: u8| boxed(b"ispe", true, &[0, 0, 0, w, 0, 0, 0, h]);
        let file = |at: u32| {
            let place = |id: u8, method: u8, off: u32, len: usize| [&[0, id, 0, method, 0, 0, 0, 1][..], &off.to_be_bytes(), &(len as u32).to_be_bytes()].concat();
            let mut iloc = boxed(b"iloc", true, &[&[0x44, 0, 0, 3][..], &place(1, 1, 0, 8), &place(2, 0, at, a.len()), &place(3, 0, at + a.len() as u32, b.len())].concat());
            iloc[8] = 1;
            let meta = boxed(b"meta", true, &[
                boxed(b"pitm", true, &[0, 1]),
                boxed(b"iinf", true, &[vec![0, 3], infe(1, b"grid"), infe(2, b"av01"), infe(3, b"av01")].concat()),
                iloc,
                boxed(b"iref", true, &boxed(b"dimg", false, &[0, 1, 0, 2, 0, 2, 0, 3])),
                boxed(b"iprp", false, &[boxed(b"ipco", false, &[ispe(100, 60), boxed(b"irot", false, &[1]), ispe(64, 64)].concat()), boxed(b"ipma", true, &[0, 0, 0, 3, 0, 1, 2, 1, 0x82, 0, 2, 1, 3, 0, 3, 1, 3])].concat()),
                boxed(b"idat", false, &grid),
            ].concat());
            [boxed(b"ftyp", false, b"mif1\0\0\0\0avif"), meta].concat()
        };
        let head = file(0).len() as u32 + 8;
        let all = [file(head), boxed(b"mdat", false, &[a.clone(), b.clone()].concat())].concat();
        let t = crate::tool::Temp::new().unwrap();
        let f = t.0.join("a.heic");
        std::fs::write(&f, &all).unwrap();
        let i = crate::img::open(&f, (0, 0), &no).unwrap();
        assert_eq!((i.width(), i.height()), (60, 100));
        // a quarter turn counter-clockwise: the left (red) goes to the bottom
        let p = |y| i.to_rgb8().get_pixel(30, y).0;
        assert!(p(90)[0] > 230 && p(90)[2] < 25 && p(10)[2] > 230 && p(10)[0] < 25, "{:?} {:?}", p(90), p(10));
        for cut in (0..all.len()).step_by(37) {
            let _ = parse(&all[..cut]);
        }
    }
}
