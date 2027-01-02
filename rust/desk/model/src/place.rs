//! Where the person puts a widget: from which corner or middle of the monitor it is counted, so that it stays in its place
//! on a monitor of another size. And what helps the hand: lines to stick to, and a size that follows the corner.
use serde::{Deserialize, Serialize};

/// Left, top, right, bottom, in units of 1/96 inch.
pub type Box4 = [f32; 4];
/// Without a line near it, a widget stops at each of these.
pub const CELL: f32 = 8.0;
/// How near a line takes it.
pub const NEAR: f32 = 7.0;
/// From the edge of the monitor, and from one widget to the next.
pub const MARGIN: f32 = 28.0;
pub const GAP: f32 = 14.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Anchor {
    #[default]
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}
const ALL: [Anchor; 9] = [Anchor::TopLeft, Anchor::Top, Anchor::TopRight, Anchor::Left, Anchor::Center, Anchor::Right, Anchor::BottomLeft, Anchor::Bottom, Anchor::BottomRight];
impl Anchor {
    /// 0, a half or 1, across and down.
    fn parts(self) -> [f32; 2] {
        let n = ALL.iter().position(|a| *a == self).unwrap_or(0);
        [(n % 3) as f32 / 2.0, (n / 3) as f32 / 2.0]
    }
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    /// As the engine names it. Empty: the main one, whichever it is.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub monitor: String,
    pub anchor: Anchor,
    /// From the same point of the monitor, to the right and down.
    pub x: i32,
    pub y: i32,
}
impl Place {
    /// `area`: the monitor without its bars. It never leaves it; what is larger than it begins where it begins.
    pub fn at(&self, [w, h]: [f32; 2], area: Box4) -> Box4 {
        let [px, py] = self.anchor.parts();
        let on = |from: f32, to: f32, part: f32, by: i32, size: f32| (from + (to - from - size) * part + by.clamp(-20_000, 20_000) as f32).min(to - size).max(from);
        let (x, y) = (on(area[0], area[2], px, self.x, w), on(area[1], area[3], py, self.y, h));
        [x, y, x + w, y + h]
    }
    /// The one that gives `b` back, counted from what it is nearest to.
    pub fn of(b: Box4, area: Box4, monitor: &str) -> Self {
        let part = |lo: f32, hi: f32, from: f32, to: f32| {
            let middle = ((lo + hi) / 2.0 - from) / (to - from).max(1.0);
            // in the middle only what is: a column at the side stays at the side on a wider monitor
            if (middle - 0.5).abs() < 0.12 { 1 } else if middle < 0.5 { 0 } else { 2 }
        };
        let anchor = ALL[part(b[1], b[3], area[1], area[3]) * 3 + part(b[0], b[2], area[0], area[2])];
        let [px, py] = anchor.parts();
        let by = |v: f32, from: f32, to: f32, part: f32, size: f32| (v - from - (to - from - size) * part).round() as i32;
        Self { monitor: monitor.into(), anchor, x: by(b[0], area[0], area[2], px, b[2] - b[0]), y: by(b[1], area[1], area[3], py, b[3] - b[1]) }
    }
}

pub fn moved(b: Box4, [x, y]: [f32; 2]) -> Box4 {
    [b[0] + x, b[1] + y, b[2] + x, b[3] + y]
}
pub fn touch(a: Box4, b: Box4) -> bool {
    a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
}
/// Brought inside.
pub fn within(b: Box4, area: Box4) -> Box4 {
    let by = |lo: f32, hi: f32, from: f32, to: f32| (to - hi).min(0.0).max(from - lo);
    moved(b, [by(b[0], b[2], area[0], area[2]), by(b[1], b[3], area[1], area[3])])
}
/// Where `b` stops when it is let go near there, and the lines that it stuck to, each from one point to another.
/// `free`: no lines and no grid, as with Alt held.
pub fn snap(b: Box4, others: &[Box4], area: Box4, free: bool) -> (Box4, Vec<Box4>) {
    let b = within(b, area);
    if free {
        return (b, vec![]);
    }
    // for each way: how far to go, and where the line is
    let way = |n: usize| -> (f32, Option<f32>) {
        let (lo, hi, middle) = (b[n], b[n + 2], (b[n] + b[n + 2]) / 2.0);
        let mut near: Option<(f32, f32)> = None;
        let mut ask = |from: f32, to: f32| {
            let by = to - from;
            if by.abs() <= NEAR && near.is_none_or(|x| by.abs() < x.0.abs()) {
                near = Some((by, to));
            }
        };
        ask(middle, (area[n] + area[n + 2]) / 2.0);
        ask(lo, area[n] + MARGIN);
        ask(hi, area[n + 2] - MARGIN);
        for o in others {
            ask(lo, o[n]);
            ask(hi, o[n + 2]);
            ask(middle, (o[n] + o[n + 2]) / 2.0);
            // beside it, only when it is beside it
            let across = 1 - n;
            if b[across] < o[across + 2] && b[across + 2] > o[across] {
                ask(lo, o[n + 2] + GAP);
                ask(hi, o[n] - GAP);
            }
        }
        near.map_or_else(|| (((lo - area[n]) / CELL).round() * CELL + area[n] - lo, None), |(by, at)| (by, Some(at)))
    };
    let ((x, across), (y, down)) = (way(0), way(1));
    let to = within(moved(b, [x, y]), area);
    let mut lines = vec![];
    // as long as what it has in common with the others
    let reach = |n: usize, at: f32| {
        let with = others.iter().filter(|o| [o[n], o[n + 2], (o[n] + o[n + 2]) / 2.0].iter().any(|v| (v - at).abs() < 0.6) || (o[n] - GAP - at).abs() < 0.6 || (o[n + 2] + GAP - at).abs() < 0.6);
        let m = 1 - n;
        let mut all = with.fold(None::<[f32; 2]>, |l, o| Some(l.map_or([o[m], o[m + 2]], |l| [l[0].min(o[m]), l[1].max(o[m + 2])])));
        all = all.map(|l| [l[0].min(to[m]), l[1].max(to[m + 2])]);
        all.unwrap_or([area[m], area[m + 2]])
    };
    if let Some(at) = across.filter(|_| (to[0] - b[0] - x).abs() < 0.01) {
        let [a, z] = reach(0, at);
        lines.push([at, a, at, z]);
    }
    if let Some(at) = down.filter(|_| (to[1] - b[1] - y).abs() < 0.01) {
        let [a, z] = reach(1, at);
        lines.push([a, at, z, at]);
    }
    (to, lines)
}
/// The corner or the side that the hand holds: -1 is left or top, 1 is right or bottom, 0 is neither.
pub type Grip = [i8; 2];
/// How many times larger a widget is when its corner goes from where it was to the mouse: the corner across from it stays.
pub fn pulled(b: Box4, [gx, gy]: Grip, by: [f32; 2]) -> f32 {
    let size = [(b[2] - b[0]).max(1.0), (b[3] - b[1]).max(1.0)];
    let d = [by[0] * f32::from(gx), by[1] * f32::from(gy)];
    // along the line from corner to corner
    let long = size[0] * size[0] + size[1] * size[1];
    (1.0 + (d[0] * size[0] + d[1] * size[1]) / long).max(0.05)
}
/// A box of another size with the corner across from `grip` where it was.
pub fn held(b: Box4, [gx, gy]: Grip, [w, h]: [f32; 2]) -> Box4 {
    let x = if gx < 0 { b[2] - w } else { b[0] };
    let y = if gy < 0 { b[3] - h } else { b[1] };
    [x, y, x + w, y + h]
}
/// The first place for something new: beside what is there, from the left and from the top, or the middle when it is full.
pub fn room([w, h]: [f32; 2], others: &[Box4], area: Box4) -> Box4 {
    let (left, top) = (area[0] + MARGIN, area[1] + MARGIN);
    let mut x = left;
    while x + w <= area[2] - MARGIN {
        let mut y = top;
        while y + h <= area[3] - MARGIN {
            let b = [x, y, x + w, y + h];
            match others.iter().find(|o| touch([b[0] - GAP + 1.0, b[1] - GAP + 1.0, b[2] + GAP - 1.0, b[3] + GAP - 1.0], **o)) {
                Some(o) => y = (o[3] + GAP).max(y + CELL),
                None => return b,
            }
        }
        x += CELL * 4.0;
    }
    let (x, y) = ((area[0] + area[2] - w) / 2.0, (area[1] + area[3] - h) / 2.0);
    within([x, y, x + w, y + h], area)
}

#[cfg(test)]
mod tests {
    use super::*;
    const AREA: Box4 = [0.0, 32.0, 1920.0, 1000.0];
    #[test]
    fn a_place_gives_back_the_same_box() {
        for b in [[28.0, 64.0, 348.0, 214.0], [1572.0, 64.0, 1892.0, 300.0], [730.0, 850.0, 1190.0, 976.0], [800.0, 400.0, 1120.0, 600.0], [28.0, 900.0, 348.0, 1000.0]] {
            assert_eq!(Place::of(b, AREA, "").at([b[2] - b[0], b[3] - b[1]], AREA), b);
        }
        // on a larger monitor the side stays at the side and the middle in the middle
        let big = [0.0, 32.0, 3840.0, 2100.0];
        assert_eq!(Place::of([1572.0, 64.0, 1892.0, 214.0], AREA, "").at([320.0, 150.0], big), [3492.0, 64.0, 3812.0, 214.0]);
        assert_eq!(Place::of([800.0, 850.0, 1120.0, 1000.0], AREA, "").at([320.0, 150.0], big), [1760.0, 1950.0, 2080.0, 2100.0]);
        // what comes from a file never leaves the monitor
        let wild = Place { x: i32::MAX, y: i32::MIN, ..Default::default() };
        assert_eq!(wild.at([320.0, 150.0], AREA), [1600.0, 32.0, 1920.0, 182.0]);
        assert_eq!(wild.at([4000.0, 4000.0], AREA)[..2], [0.0, 32.0]);
    }
    #[test]
    fn it_sticks_to_what_is_near() {
        let other = [28.0, 64.0, 348.0, 214.0];
        // under another one, with the same left edge
        let (b, l) = snap([32.0, 224.0, 352.0, 374.0], &[other], AREA, false);
        assert_eq!((b, l.len()), ([28.0, 228.0, 348.0, 378.0], 2));
        // near nothing it stops at the grid, which begins where the area does
        let (b, l) = snap([501.0, 501.0, 821.0, 651.0], &[other], AREA, false);
        assert_eq!((b[0] % CELL, (b[1] - 32.0) % CELL, l.len()), (0.0, 0.0, 0));
        // free, and never outside
        assert_eq!(snap([501.0, 501.0, 821.0, 651.0], &[other], AREA, true).0[0], 501.0);
        assert_eq!(snap([-90.0, 2000.0, 230.0, 2150.0], &[], AREA, true).0, [0.0, 850.0, 320.0, 1000.0]);
    }
    #[test]
    fn the_corner_follows_the_hand() {
        let b = [100.0, 100.0, 420.0, 250.0];
        assert!((pulled(b, [1, 1], [320.0, 150.0]) - 2.0).abs() < 1e-4 && (pulled(b, [-1, -1], [160.0, 75.0]) - 0.5).abs() < 1e-4);
        assert_eq!(held(b, [-1, 1], [160.0, 75.0]), [260.0, 100.0, 420.0, 175.0]);
        assert!(pulled(b, [1, 1], [-9999.0, -9999.0]) > 0.0);
    }
    #[test]
    fn a_new_one_is_over_no_other() {
        let mut all: Vec<Box4> = vec![];
        for _ in 0..15 {
            let b = room([320.0, 150.0], &all, AREA);
            assert!(!all.iter().any(|o| touch(*o, b)) && within(b, AREA) == b, "{b:?}");
            all.push(b);
        }
        assert_eq!(within(room([320.0, 150.0], &[AREA], AREA), AREA), room([320.0, 150.0], &[AREA], AREA));
    }
}
