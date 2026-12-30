//! The last pieces of the screen, and which of them hold the last seconds.
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub file: PathBuf,
    /// Seconds since the session began.
    pub start: f64,
    pub end: f64,
    pub bytes: u64,
    /// Pieces of another part do not go in the same file: the size of the screen changed, or it was away for too long.
    pub part: u32,
    pub hevc: bool,
}

/// Longer than this without a picture is another file: nobody wants to see a still one for an hour.
pub const HOLE: f64 = 8.0;

/// How many bytes the last seconds may take, at `rate` bits per second. Asked each time: the seconds may change while it records.
pub fn room(rate: u64, seconds: u32) -> u64 {
    rate / 8 * (u64::from(seconds) + 4) * 3 / 2
}

#[derive(Default)]
pub struct Ring {
    pub pieces: VecDeque<Piece>,
    bytes: u64,
}
impl Ring {
    pub fn push(&mut self, p: Piece) {
        self.bytes += p.bytes;
        self.pieces.push_back(p);
    }
    /// The pieces that nobody needs any more: older than `seconds`, or over the room there is.
    pub fn prune(&mut self, seconds: f64, room: u64) -> Vec<PathBuf> {
        let Some(now) = self.pieces.back().map(|p| p.end) else { return vec![] };
        let mut out = vec![];
        while self.pieces.front().is_some_and(|p| p.end <= now - seconds || self.bytes > room) {
            let p = self.pieces.pop_front().expect("it has one");
            self.bytes -= p.bytes;
            out.push(p.file);
        }
        out
    }
    /// The pieces with the `seconds` before `until`, a video for each part, the oldest first. The first piece begins a little earlier: a
    /// video can only begin at the start of a piece. What is shorter than a second is only the screen on its way to another size.
    pub fn cover(&self, until: f64, seconds: f64) -> Vec<Vec<Piece>> {
        let Some(last) = self.pieces.iter().rfind(|p| p.start < until) else { return vec![] };
        let from = last.end.min(until) - seconds;
        let all: Vec<Piece> = self.pieces.iter().filter(|p| p.end > from + 0.02 && p.start < until).cloned().collect();
        all.chunk_by(|a, b| a.part == b.part).filter(|l| l[0].part == last.part || l[l.len() - 1].end - l[0].start > 0.9).map(<[Piece]>::to_vec).collect()
    }
    /// How much there is to keep now.
    pub fn seconds(&self) -> f64 {
        let Some(last) = self.pieces.back() else { return 0.0 };
        self.pieces.iter().find(|p| p.part == last.part).map_or(0.0, |p| last.end - p.start)
    }
}

/// `r1-000012.ts,11.000000,12.000000`
pub fn line(l: &str) -> Option<(String, f64, f64)> {
    let mut i = l.trim().split(',');
    let (name, start, end) = (i.next()?, i.next()?.parse().ok()?, i.next()?.parse().ok()?);
    Path::new(name).extension().is_some_and(|e| e == "ts").then(|| (name.into(), start, end))
}

/// When the first picture of a piece is shown, in seconds: the list of ffmpeg says zero for the first piece of all.
/// `near`: the clock of these files starts again every 26 hours.
pub fn first_picture(ts: &[u8], near: f64) -> Option<f64> {
    const TURN: f64 = (1u64 << 33) as f64 / 90_000.0;
    for p in ts.chunks_exact(188) {
        let pid = u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]);
        if p[0] != 0x47 || pid != 0x100 || p[1] & 0x40 == 0 {
            continue;
        }
        let skip = if p[3] & 0x20 != 0 { 5 + usize::from(p[4]) } else { 4 };
        let b = p.get(skip..skip + 14)?;
        if b[..3] != [0, 0, 1] || b[7] & 0x80 == 0 {
            return None;
        }
        let n = |i: usize| u64::from(b[i]);
        let ticks = (n(9) >> 1 & 7) << 30 | n(10) << 22 | (n(11) >> 1) << 15 | n(12) << 7 | n(13) >> 1;
        let t = ticks as f64 / 90_000.0;
        return Some(t + ((near - t) / TURN).round() * TURN);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ring(n: u32) -> Ring {
        let mut r = Ring::default();
        for i in 0..n {
            r.push(Piece { file: format!("p{i}.ts").into(), start: f64::from(i), end: f64::from(i) + 1.0, bytes: 10, part: 0, hevc: false });
        }
        r
    }
    fn names(l: &[Vec<Piece>]) -> Vec<&str> {
        assert!(l.len() < 2);
        l.iter().flatten().map(|p| p.file.to_str().unwrap()).collect()
    }
    #[test]
    fn the_last_seconds() {
        let mut r = ring(10);
        assert_eq!(names(&r.cover(10.0, 3.0)), ["p7.ts", "p8.ts", "p9.ts"]);
        assert_eq!(names(&r.cover(9.5, 3.0)), ["p6.ts", "p7.ts", "p8.ts", "p9.ts"], "never less than was asked");
        assert_eq!(names(&r.cover(12.0, 2.0)), ["p8.ts", "p9.ts"], "asked a little after the last one");
        assert_eq!(r.cover(10.0, 300.0)[0].len(), 10, "all there is");
        assert!(Ring::default().cover(5.0, 30.0).is_empty() && r.cover(0.0, 5.0).is_empty());
        // the screen changed its size: what was before cannot be joined
        r.push(Piece { file: "q.ts".into(), start: 10.2, end: 11.0, bytes: 10, part: 1, hevc: false });
        let l = r.cover(11.0, 5.0);
        assert_eq!(l.iter().map(|l| l.iter().map(|p| p.file.to_str().unwrap()).collect::<Vec<_>>()).collect::<Vec<_>>(), [vec!["p6.ts", "p7.ts", "p8.ts", "p9.ts"], vec!["q.ts"]], "so it is another video");
        assert!((r.seconds() - 0.8).abs() < 1e-9);
        r.push(Piece { file: "z.ts".into(), start: 11.2, end: 12.2, bytes: 10, part: 2, hevc: false });
        assert_eq!(names(&r.cover(12.2, 1.6)), ["z.ts"], "less than a second is not one");
    }
    #[test]
    fn it_never_grows() {
        let mut r = ring(100);
        assert_eq!(r.prune(30.0, u64::MAX).len(), 70);
        assert_eq!((r.pieces.len(), r.seconds()), (30, 30.0));
        assert!(r.prune(30.0, u64::MAX).is_empty());
        assert_eq!(r.prune(30.0, 95).len(), 21, "the room counts too");
        assert_eq!((r.pieces.len(), r.prune(0.0, u64::MAX).len(), r.pieces.len()), (9, 9, 0));
        // five minutes at the full rate fit, also when they were half a minute when the capture began
        let mut r = ring(0);
        for i in 0..400 {
            r.push(Piece { file: "p".into(), start: f64::from(i), end: f64::from(i) + 1.0, bytes: 1_000_000, part: 0, hevc: false });
            r.prune(302.0, room(8_000_000, if i < 40 { 30 } else { 300 }));
        }
        assert_eq!(r.seconds(), 302.0);
    }
    #[test]
    fn lines_and_times() {
        assert_eq!(line("p000012.ts,11.5,12.516667\r\n"), Some(("p000012.ts".into(), 11.5, 12.516667)));
        assert!(line("frame=1").is_none() && line("a.ts,x,1").is_none() && line("").is_none());
        // 1.816667 s, as the muxer writes it, after a table and with an adaptation field
        let ticks = 163_500u64;
        let mut p = vec![0xFF; 188 * 2];
        (p[0], p[1], p[2], p[3]) = (0x47, 0x40, 0, 0x10);
        let v = &mut p[188..];
        (v[0], v[1], v[2], v[3], v[4]) = (0x47, 0x41, 0, 0x30, 7);
        v[12..26].copy_from_slice(&[0, 0, 1, 0xE0, 0, 0, 0x80, 0x80, 5, 0x21 | (ticks >> 29) as u8 & 0xE, (ticks >> 22) as u8, (ticks >> 14) as u8 | 1, (ticks >> 7) as u8, (ticks << 1) as u8 | 1]);
        assert!((first_picture(&p, 3.0).unwrap() - 1.816_667).abs() < 1e-5);
        assert!((first_picture(&p, 95_445.0).unwrap() - 95_445.534_2).abs() < 1e-3, "after the clock started again");
        assert!(first_picture(&p[..188], 0.0).is_none() && first_picture(b"junk", 0.0).is_none());
    }
}
