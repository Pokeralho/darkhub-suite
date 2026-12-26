//! Where each block of the disk map goes, how it moves there and how it is painted. Only arithmetic: nothing here reads the disk or
//! waits, so the same tree, size and order always give the same map.
use crate::diskscan::Node;
use dh_core::theme::{P, oklch};
use eframe::egui::{Color32, Mesh, Pos2, Rect, Vec2, emath::GuiRounding, epaint::{RectShape, TessellationOptions, Tessellator}, pos2, vec2};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// The key of the place a map was read from.
pub const TOP: u64 = 0xcbf2_9ce4_8422_2325;
/// Names an item by the folder it is in: the same in every reading of the place and in the filtered copy of the tree.
pub fn key(up: u64, name: &str) -> u64 {
    // FNV-1a; no name has a slash
    name.bytes().chain([b'\\']).fold(up, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}
pub fn key_of(names: &[String]) -> u64 {
    names.iter().fold(TOP, |k, n| key(k, n))
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum What {
    File,
    Folder,
    /// Items that are too small to draw one by one.
    Smaller,
    // what a whole drive has besides its files
    Unread,
    Unseen,
    Bin,
    Free,
}
impl What {
    /// Of the blocks that are not an item: a key no name can have.
    fn key(self, up: u64) -> u64 {
        key(up, ["", "", "\\s", "\\r", "\\r", "\\b", "\\f"][self as usize])
    }
    pub fn item(self) -> bool {
        matches!(self, Self::File | Self::Folder)
    }
}

/// `up` of what is not inside another block.
pub const NONE: u32 = u32::MAX;

/// A block of the map. Folders come before what they have inside.
#[derive(Clone, Debug)]
pub struct Cell {
    /// From the corner of the map.
    pub rect: Rect,
    pub key: u64,
    pub size: u64,
    /// The block it is in.
    pub up: u32,
    /// Index in the list of its folder; of `Smaller`, how many items they are.
    pub at: u32,
    pub what: What,
    pub depth: u8,
    /// Category and class.
    pub kind: [u8; 2],
    pub tag: u8,
    /// A folder whose items are not drawn.
    pub closed: bool,
}

/// What a plan is made from.
pub struct Want {
    pub root: Arc<Node>,
    /// The folder on screen: the way to it, and its key.
    pub place: Vec<u32>,
    pub key: u64,
    pub size: Vec2,
    /// Side of the smallest block, in points.
    pub detail: f32,
    /// Folders the person opened where they are, although what they have is small.
    pub opened: HashSet<u64>,
    pub tags: HashMap<u64, u8>,
    /// Still being read: nobody changes place.
    pub live: bool,
    /// Just entered: this folder is put in order.
    pub fresh: bool,
    /// Blocks of a whole drive after its files, with their bytes. Of `Unread` and `Unseen`: with the files, which are taken off here,
    /// where the sizes are the ones that are drawn.
    pub rest: Vec<(What, u64)>,
}

/// Where things were, so that a map that grows does not shuffle.
#[derive(Default)]
pub struct Order {
    seats: HashMap<u64, Seat>,
    next: u32,
}
#[derive(Clone, Copy)]
struct Seat {
    rank: u32,
    row: Row,
}
/// What a block did in the last plan.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Row {
    New,
    Inside,
    /// It started a column at the left, or a line at the top, of the place that was left.
    Column,
    Line,
}

#[derive(Clone)]
pub struct Plan {
    pub root: Arc<Node>,
    pub place: Vec<u32>,
    pub key: u64,
    pub size: Vec2,
    pub cells: Vec<Cell>,
}
impl Plan {
    /// The names from the root of the tree to an item. None for a block that is not one.
    pub fn names(&self, i: usize) -> Option<Vec<String>> {
        let mut way: Vec<u32> = self.above(i).map(|c| c.at).collect();
        way.reverse();
        let mut n = &*self.root;
        let names = self.place.iter().chain(&way).map(|i| {
            n = n.list().get(*i as usize)?;
            Some(n.name.to_string())
        });
        if self.cells.get(i)?.what.item() { names.collect() } else { None }
    }
    /// A block and the ones it is in, from the inside out.
    fn above(&self, i: usize) -> impl Iterator<Item = &Cell> {
        std::iter::successors(self.cells.get(i), |c| self.cells.get(c.up as usize))
    }
    pub fn find(&self, key: u64) -> Option<usize> {
        self.cells.iter().position(|c| c.key == key)
    }
    /// The item of a block.
    pub fn node(&self, i: usize) -> Option<&Node> {
        let c = self.cells.get(i).filter(|c| c.what.item())?;
        let up = if c.up == NONE { self.root.follow(&self.place)? } else { self.node(c.up as usize)? };
        up.list().get(c.at as usize)
    }
    /// The item nearest to another one in a direction, among the ones as deep as it.
    pub fn beside(&self, from: usize, to: Vec2) -> Option<usize> {
        let a = self.cells.get(from)?;
        let (along, across) = if to.x != 0.0 { (0, 1) } else { (1, 0) };
        let far = |c: &Cell| {
            let gap = if to.x + to.y > 0.0 { c.rect.min[along] - a.rect.max[along] } else { a.rect.min[along] - c.rect.max[along] };
            // one that is not right in front counts as much farther
            let off = (c.rect.min[across] - a.rect.max[across]).max(a.rect.min[across] - c.rect.max[across]).max(0.0);
            (gap > -1.5).then(|| gap.max(0.0) + 4.0 * off + 0.2 * (c.rect.center()[across] - a.rect.center()[across]).abs())
        };
        let near = self.cells.iter().enumerate().filter(|(i, c)| *i != from && c.depth == a.depth && c.what.item());
        near.filter_map(|(i, c)| Some((i, far(c)?))).min_by(|x, y| x.1.total_cmp(&y.1)).map(|x| x.0)
    }
}
/// The innermost block at a point. `rects`: where they are on screen now.
pub fn hit(rects: &[Rect], at: Pos2) -> Option<usize> {
    rects.iter().rposition(|r| r.contains(at))
}

/// More blocks than this say nothing and cost a lot: the smallest ones are put together.
const MOST: usize = 20_000;

pub fn plan(w: &Want, order: &mut Order) -> Plan {
    let mut side = w.detail;
    let cells = loop {
        let mut m = Maker { w, order, side, out: vec![] };
        if let Some(n) = w.root.follow(&w.place) {
            m.fill(n, w.key, Rect::from_min_size(Pos2::ZERO, w.size), 0, NONE);
        }
        if m.out.len() <= MOST {
            break m.out;
        }
        side *= 1.5;
    };
    Plan { root: w.root.clone(), place: w.place.clone(), key: w.key, size: w.size, cells }
}

struct Item<'a> {
    key: u64,
    size: u64,
    at: u32,
    what: What,
    kind: [u8; 2],
    node: Option<&'a Node>,
}
struct Maker<'a> {
    w: &'a Want,
    order: &'a mut Order,
    side: f32,
    out: Vec<Cell>,
}
impl Maker<'_> {
    /// Divides `r` among the items of a folder. False when none of them is large enough to be seen.
    fn fill(&mut self, folder: &Node, id: u64, r: Rect, depth: u8, up: u32) -> bool {
        // read once: the tree may be growing
        let mut all: Vec<(u32, &Node, u64)> = folder.here().map(|(i, n)| (i, n, n.size())).collect();
        let mut read: u64 = all.iter().map(|c| c.2).sum();
        // what came in since the block around it was measured waits for the next plan: nothing says more than what it is in
        if let Some(most) = self.out.get(up as usize).map(|c| c.size).filter(|most| *most < read) {
            let part = most as f64 / read as f64;
            all.iter_mut().for_each(|c| c.2 = (c.2 as f64 * part) as u64);
            read = all.iter().map(|c| c.2).sum();
        }
        let rest: Vec<(What, u64)> = if up == NONE { self.w.rest.iter().map(|(w, n)| (*w, if matches!(w, What::Unread | What::Unseen) { n.saturating_sub(read) } else { *n })).collect() } else { vec![] };
        let sum = read + rest.iter().map(|b| b.1).sum::<u64>();
        // one that the person opened shows what it has, down to where it still can be pointed at
        let side = if self.w.opened.contains(&id) { self.side.min(2.0) } else { self.side };
        let least = f64::from(side * side) * sum as f64 / f64::from(r.area());
        let (mut items, mut small, mut kinds) = (vec![], (0, 0), [[0u64; 16]; 2]);
        for (at, n, size) in all {
            if size > 0 && size as f64 >= least {
                items.push(Item { key: key(id, &n.name), size, at, what: if n.dir() { What::Folder } else { What::File }, kind: [n.category() as u8, n.class() as u8], node: Some(n) });
            } else {
                small = (small.0 + 1, small.1 + size);
                kinds[0][n.category()] += size;
                kinds[1][n.class()] += size;
            }
        }
        if items.is_empty() && up != NONE {
            return false;
        }
        self.sort(&mut items, up == NONE && self.w.fresh);
        let more = [(What::Smaller, small.1)].into_iter().chain(rest).filter(|b| b.1 > 0);
        // together they have the colour of most of what they are
        let most = kinds.map(|k| (0u8..).zip(k).max_by_key(|x| x.1).map_or(0, |x| x.0));
        items.extend(more.map(|(what, size)| Item { key: what.key(id), size, at: small.0, what, kind: if what == What::Smaller { most } else { [0; 2] }, node: None }));
        let sizes: Vec<f64> = items.iter().map(|i| i.size as f64).collect();
        let was: Vec<Row> = items.iter().map(|i| self.order.seats.get(&i.key).map_or(Row::New, |s| s.row)).collect();
        for (i, (rect, row)) in items.into_iter().zip(rows(&sizes, &was, r)) {
            self.order.seats.entry(i.key).or_insert(Seat { rank: 0, row }).row = row;
            if self.out.len() > MOST {
                return true; // `plan` starts again with larger ones
            }
            let (me, rect) = (self.out.len(), rect.shrink(0.5f32.min(rect.width() / 4.0).min(rect.height() / 4.0)));
            self.out.push(Cell { rect, key: i.key, size: i.size, up, at: i.at, what: i.what, depth, kind: i.kind, tag: self.w.tags.get(&i.key).copied().unwrap_or(0), closed: false });
            if i.what == What::Folder && let Some(n) = i.node {
                let inside = inside(rect);
                let room = inside.width().min(inside.height()) > side.max(2.0);
                self.out[me].closed = !(room && depth < 60 && self.fill(n, i.key, inside, depth + 1, me as u32));
            }
        }
        true
    }
    /// The first one seen comes first, and new ones after them: what is on screen stays where it is. When all is read, one that is
    /// at least three times larger than the one before it passes it.
    fn sort(&mut self, items: &mut [Item], fresh: bool) {
        let seats = &mut self.order.seats;
        if fresh {
            items.sort_by_key(|i| (Reverse(i.size), i.at));
            items.iter().for_each(|i| _ = seats.remove(&i.key));
        } else {
            items.sort_by_key(|i| (seats.get(&i.key).map_or(NONE, |s| s.rank), Reverse(i.size), i.at));
            if !self.w.live {
                for n in 1..items.len() {
                    let mut n = n;
                    while n > 0 && items[n].size / 3 >= items[n - 1].size {
                        items.swap(n, n - 1);
                        n -= 1;
                    }
                }
            }
        }
        let ranks = items.iter().map(|i| seats.get(&i.key).map_or(NONE, |s| s.rank));
        let again = !ranks.is_sorted();
        for i in items.iter() {
            let s = seats.entry(i.key).or_insert(Seat { rank: NONE, row: Row::New });
            if again || s.rank == NONE {
                self.order.next += 1;
                s.rank = self.order.next;
            }
        }
    }
}

/// The name of a folder goes over what it has inside, when there is room for both.
pub const HEAD: f32 = 20.0;
pub fn titled(r: Rect) -> bool {
    r.width() >= 46.0 && r.height() >= 32.0
}
fn inside(r: Rect) -> Rect {
    let pad = if r.width().min(r.height()) > 40.0 { 2.0 } else { 1.0 };
    let r = r.shrink(pad);
    if titled(r.expand(pad)) { r.with_min_y(r.top() + HEAD - pad) } else { r }
}

/// Squarified lines of blocks in the order they come, inside `r`. What a block did last time weighs in: as long as a line still
/// looks good it keeps its blocks, so they grow where they are instead of jumping from line to line.
fn rows(sizes: &[f64], was: &[Row], r: Rect) -> Vec<(Rect, Row)> {
    let (mut x, mut y, mut w, mut h) = (f64::from(r.left()), f64::from(r.top()), f64::from(r.width()), f64::from(r.height()));
    let scale = w * h / sizes.iter().sum::<f64>().max(1.0);
    let mut out = Vec::with_capacity(sizes.len());
    while out.len() < sizes.len() {
        let first = out.len();
        let column = match was[first] { Row::Column => w * 1.3 >= h, Row::Line => w >= h * 1.3, _ => w >= h };
        let side = if column { h } else { w }.max(1e-3);
        // how far from a square the worst one of a line is
        let worst = |sum: f64, max: f64, min: f64| (side * side * max / (sum * sum)).max(sum * sum / (side * side * min));
        let a = (sizes[first] * scale).max(1e-9);
        let (mut sum, mut max, mut min, mut n) = (a, a, a, 1);
        while let Some(s) = sizes.get(first + n) {
            let a = (s * scale).max(1e-9);
            let (now, then) = (worst(sum, max, min), worst(sum + a, max.max(a), min.min(a)));
            let limit = match was[first + n] { Row::New => now, Row::Inside => (now * 1.6).max(3.0), _ => now * 0.6 };
            if then > limit {
                break;
            }
            (sum, max, min, n) = (sum + a, max.max(a), min.min(a), n + 1);
        }
        let (thick, mut at) = (sum / side, 0.0);
        for (k, s) in sizes[first..first + n].iter().enumerate() {
            let long = (s * scale).max(1e-9) / sum * side;
            let (l, t, wide, tall) = if column { (x, y + at, thick, long) } else { (x + at, y, long, thick) };
            let row = if k > 0 { Row::Inside } else if column { Row::Column } else { Row::Line };
            out.push((Rect::from_min_size(pos2(l as f32, t as f32), vec2(wide as f32, tall as f32)), row));
            at += long;
        }
        if column { (x, w) = (x + thick, (w - thick).max(0.0)) } else { (y, h) = (y + thick, (h - thick).max(0.0)) }
    }
    out
}

// ---- movement ----

/// `r` seen from `a`, now seen from `b`.
fn carried(r: Rect, a: Rect, b: Rect) -> Rect {
    let k = b.size() / a.size().max(Vec2::splat(0.01));
    let p = |p: Pos2| b.min + (p - a.min) * k;
    Rect::from_min_max(p(r.min), p(r.max))
}

/// The same picture in another size, until there is a plan for it.
pub fn fit(rects: &mut [Rect], from: Vec2, to: Vec2) {
    let (a, b) = (Rect::from_min_size(Pos2::ZERO, from), Rect::from_min_size(Pos2::ZERO, to));
    rects.iter_mut().for_each(|r| *r = carried(*r, a, b));
}

/// The way of each block from where it is on screen to where a new plan puts it.
pub struct Glide {
    from: Vec<Rect>,
    /// How much of it is there at the start. What was not on screen fades in, and so does what would fly over the others to its place.
    seen: Vec<f32>,
    gone: Vec<Gone>,
}
/// A block that is not where it was any more, or is split now: it fades out over the block `over` of the new plan.
#[derive(Clone)]
struct Gone {
    over: u32,
    rect: Rect,
    cell: Cell,
    seen: f32,
}
impl Glide {
    /// `old`: the plan on screen; `shown`: where its blocks are at this moment, on a map of the size of the new one, and the part of the
    /// way they went when they are not there yet. None when nothing would move a whole point and nothing that can be told apart goes.
    pub fn new(old: &Plan, shown: &[Rect], way: Option<(&Self, f32)>, new: &Plan) -> Option<Self> {
        let seen = |i: usize| way.map_or(1.0, |w| w.0.alpha(i, w.1));
        let was: HashMap<u64, usize> = old.cells.iter().zip(0..).map(|(c, i)| (c.key, i)).collect();
        let [before, whole] = [old.size, new.size].map(|s| Rect::from_min_size(Pos2::ZERO, s));
        // entering a folder is a step closer to it, and leaving it a step back: the frame that both pictures have in common
        let zoom = if old.key == new.key { None } else if let Some(i) = was.get(&new.key) { Some((whole, shown[*i])) } else { new.find(old.key).map(|i| (new.cells[i].rect, whole)) };
        let loose = 0.04 * zoom.map_or(whole, |z| z.1).size().length();
        let mut g = Self { from: Vec::with_capacity(new.cells.len()), seen: Vec::with_capacity(new.cells.len()), gone: vec![] };
        let mut fresh: Vec<bool> = Vec::with_capacity(new.cells.len());
        for c in &new.cells {
            let up = new.cells.get(c.up as usize).map(|u| (u.rect, g.from[c.up as usize]));
            // where it would come from if it only went along with what it is in
            let along = up.or(zoom).map_or(c.rect, |(a, b)| carried(c.rect, a, b));
            let known = was.get(&c.key).map(|i| (shown[*i], seen(*i))).or_else(|| (c.key == old.key).then_some((whole, 1.0)));
            let inside = c.up != NONE && fresh[c.up as usize];
            // one that stays about where it is pushes the others; one that goes farther would fly over them
            let flies = known.is_some_and(|(k, _)| {
                let both = k.intersect(along).size().max(Vec2::ZERO);
                k.center().distance(along.center()) > loose && both.x * both.y < 0.25 * k.area().min(along.area())
            });
            let new = inside || flies || known.is_none() && zoom.is_none();
            fresh.push(new);
            g.seen.push(if new { 0.0 } else { known.map_or(1.0, |k| k.1) });
            g.from.push(match known {
                Some((k, _)) if !new => k,
                _ if inside || zoom.is_some() => along,
                _ => small(along),
            });
        }
        if zoom.is_none() {
            let at: HashMap<u64, u32> = new.cells.iter().zip(0..).filter(|(_, i)| !fresh[*i as usize]).map(|(c, i)| (c.key, i)).collect();
            let place = |up: u32| if up == NONE { Some(NONE) } else { at.get(&old.cells[up as usize].key).copied() };
            // what was still on its way out goes on with it
            let still = way.into_iter().flat_map(|(w, t)| w.gone.iter().filter_map(move |x| Some(Gone { over: place(x.over)?, seen: x.seen * (1.0 - t), rect: carried(x.rect, before, whole), ..x.clone() })));
            g.gone.extend(still.filter(|x| x.seen > 0.04));
            let mut over: Vec<Option<u32>> = Vec::with_capacity(old.cells.len());
            for (i, (c, r)) in old.cells.iter().zip(shown).enumerate() {
                over.push(match at.get(&c.key) {
                    Some(n) => (c.closed && !new.cells[*n as usize].closed).then_some(*n),
                    None => place(c.up).or_else(|| over[c.up as usize]), // with all it has
                });
                if let Some(over) = over[i] && r.size().min_elem() > 2.0 {
                    g.gone.push(Gone { over, rect: *r, cell: c.clone(), seen: seen(i) });
                }
            }
            g.gone.sort_by_key(|x| x.over.wrapping_add(1)); // in the order they are painted
        }
        let far = |a: Rect, b: Rect| (a.min - b.min).abs().max((a.max - b.max).abs()).max_elem();
        let moves = new.cells.iter().zip(&g.from).any(|(c, r)| far(c.rect, *r) > 1.0) || g.gone.iter().any(|x| x.rect.size().min_elem() >= 14.0);
        moves.then_some(g)
    }
    /// Where everything is after the part `t` of the way, 0..1.
    pub fn at(&self, plan: &Plan, t: f32) -> Vec<Rect> {
        plan.cells.iter().zip(&self.from).map(|(c, r)| Rect::from_min_max(r.min.lerp(c.rect.min, t), r.max.lerp(c.rect.max, t))).collect()
    }
    /// How much of a block is there after the part `t` of the way.
    pub fn alpha(&self, i: usize, t: f32) -> f32 {
        self.seen.get(i).map_or(1.0, |a| a + (1.0 - a) * t)
    }
}
fn small(r: Rect) -> Rect {
    Rect::from_center_size(r.center(), r.size() * 0.8)
}

// ---- looks ----

/// Fill of each kind of file, and whether what is written on it is dark.
type Look = (Color32, bool);
/// By category and by class, in the order of `diskfilter`; then folders by how deep they are.
pub struct Looks {
    kinds: [Vec<Look>; 2],
    folders: Vec<Color32>,
}
impl Looks {
    pub fn new() -> Self {
        let (grey, dim) = ((oklch(0.42, 0.006, 80.0), false), (oklch(0.33, 0.006, 80.0), false));
        let blue = (oklch(0.52, 0.106, 244.0), false);
        let violet = (oklch(0.66, 0.103, 298.0), true);
        let teal = (oklch(0.65, 0.104, 176.0), true);
        let orange = (oklch(0.66, 0.105, 66.0), true);
        let olive = (oklch(0.53, 0.106, 111.0), false);
        let rose = (oklch(0.54, 0.119, 0.0), false);
        let cream = (oklch(0.80, 0.045, 88.0), true);
        Self {
            kinds: [vec![dim, blue, violet, teal, orange, olive, rose, grey], vec![violet, rose, teal, orange, blue, olive, cream, grey, dim]],
            folders: (0..=6).map(|d| oklch(0.20 + 0.018 * d as f32, 0.006, 80.0)).collect(),
        }
    }
    pub fn kind(&self, by: usize, n: usize) -> Color32 {
        self.kinds[by][n].0
    }
}

/// How the map is seen now.
pub struct Paint<'a> {
    pub looks: &'a Looks,
    /// 0 by category, 1 by class.
    pub by: usize,
    /// Only this kind is lit.
    pub lit: Option<usize>,
    /// Being moved to the bin.
    pub leaving: Option<u64>,
}
impl Paint<'_> {
    /// Fill and colour of the text of a block.
    pub fn of(&self, c: &Cell) -> (Color32, Color32) {
        let k = usize::from(c.kind[self.by]);
        // a closed folder says its category, but not which types of file it has
        let known = matches!(c.what, What::File | What::Smaller) || c.what == What::Folder && self.by == 0;
        let folder = self.looks.folders[usize::from(c.depth.min(6))];
        let (fill, text) = match c.what {
            What::File => {
                let (fill, dark) = self.looks.kinds[self.by][k];
                (fill, if dark { P.ink } else { P.strong })
            }
            // the kind of what a closed folder has shows through, when its place says it
            What::Folder if c.closed && self.by == 0 => (folder.lerp_to_gamma(self.looks.kinds[0][k].0, 0.62), P.text),
            What::Folder if c.closed => (folder.lerp_to_gamma(P.line_strong, 0.5), P.text),
            What::Folder => (folder, P.text),
            // of most of what it has: without a colour it would be a hole in the map
            What::Smaller => (folder.lerp_to_gamma(self.looks.kinds[self.by][k].0, 0.36), P.text),
            What::Bin => (self.looks.kinds[0][crate::diskfilter::JUNK].0.lerp_to_gamma(P.bg, 0.55), P.text),
            _ => (P.bg, P.muted),
        };
        let off = self.lit.is_some_and(|l| l != k || !known) && (c.what != What::Folder || c.closed) || self.leaving == Some(c.key);
        if off { (fill.lerp_to_gamma(P.panel, 0.78), P.faint) } else { (fill, text) }
    }

    /// All the blocks but their titles. `shown`: where each one is now, on a map of this `size`; `way`: on their way to there;
    /// `scale`: pixels in a point.
    pub fn mesh(&self, plan: &Plan, shown: &[Rect], size: Vec2, way: Option<(&Glide, f32)>, scale: f32, how: TessellationOptions) -> Mesh {
        let (mut m, mut t) = (Mesh::default(), Tessellator::new(scale, how, [1, 1], vec![]));
        let [whole, map] = [plan.size, size].map(|s| Rect::from_min_size(Pos2::ZERO, s));
        let mut gone = way.map_or(&[][..], |w| &w.0.gone).iter().peekable();
        let mut leave = |m: &mut Mesh, t: &mut Tessellator, over: u32, r: Rect| {
            while let Some(x) = gone.next_if(|x| x.over == over) {
                self.block(m, t, &x.cell, carried(x.rect, whole, map).intersect(r), x.seen * way.map_or(0.0, |w| 1.0 - w.1), scale);
            }
        };
        leave(&mut m, &mut t, NONE, Rect::EVERYTHING);
        for (i, (c, r)) in plan.cells.iter().zip(shown).enumerate() {
            self.block(&mut m, &mut t, c, *r, way.map_or(1.0, |w| w.0.alpha(i, w.1)), scale);
            leave(&mut m, &mut t, i as u32, *r);
        }
        m
    }
    fn block(&self, m: &mut Mesh, t: &mut Tessellator, c: &Cell, r: Rect, alpha: f32, scale: f32) {
        let side = r.width().min(r.height());
        if side < 0.4 {
            return;
        }
        let fill = self.of(c).0.gamma_multiply(alpha);
        if side < 14.0 {
            let r = r.round_to_pixels(scale);
            return m.add_colored_rect(Rect::from_min_size(r.min, r.size().max(Vec2::splat(1.0 / scale))), fill);
        }
        let round = if side > 40.0 { 5 } else { 3 };
        // light from above on what is solid; an open folder is only the ground of what it has
        let solid = c.what == What::File || c.closed || c.what == What::Bin;
        let top = if solid { fill.lerp_to_gamma(Color32::WHITE.gamma_multiply(alpha), 0.075) } else { fill };
        let from = m.vertices.len();
        t.tessellate_rect(&RectShape::filled(r, round, top), m);
        if solid {
            for v in m.vertices[from..].iter_mut().filter(|v| v.color == top) {
                v.color = top.lerp_to_gamma(fill, ((v.pos.y - r.top()) / r.height()).clamp(0.0, 1.0));
            }
        }
        let line = match c.what {
            What::Unread | What::Free | What::Unseen => return unread(m, r, alpha, scale),
            What::Smaller if side > 22.0 => P.line_strong.gamma_multiply(0.35),
            // what Windows needs is not for the person to touch
            What::File | What::Folder if solid && usize::from(c.kind[0]) == crate::diskfilter::SYSTEM && side > 26.0 => P.bg.gamma_multiply(0.30),
            _ => return,
        };
        hatch(m, r.shrink(1.0), line.gamma_multiply(alpha), if c.what.item() { 7.0 } else { 9.0 }, 1.0 / scale);
    }
}
/// Room of the drive that is no file on the map.
pub fn unread(m: &mut Mesh, r: Rect, alpha: f32, scale: f32) {
    hatch(m, r.shrink(1.0), P.line_strong.gamma_multiply(0.55 * alpha), 9.0, 1.0 / scale);
}

/// Thin lines across `r`. They stay where they are on the map while the block moves, so its edges move and not the pattern.
pub fn hatch(m: &mut Mesh, r: Rect, color: Color32, step: f32, px: f32) {
    let (w, h) = (r.width(), r.height());
    let start = r.left() + r.top();
    let mut n = (start / step).floor() * step + step;
    let across = vec2(1.0, 1.0).normalized() * px;
    while n < start + w + h {
        let c = n - start;
        let (a, b) = (r.min + vec2(c.min(w), (c - w).max(0.0)), r.min + vec2((c - h).max(0.0), c.min(h)));
        let v = m.vertices.len() as u32;
        for (p, c) in [(a - across, Color32::TRANSPARENT), (b - across, Color32::TRANSPARENT), (a, color), (b, color), (a + across, Color32::TRANSPARENT), (b + across, Color32::TRANSPARENT)] {
            m.colored_vertex(p, c);
        }
        for i in [0, 2] {
            m.add_triangle(v + i, v + i + 1, v + i + 2);
            m.add_triangle(v + i + 1, v + i + 2, v + i + 3);
        }
        n += step;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diskscan::tests::{file, folder};

    fn want(root: &Arc<Node>, size: Vec2) -> Want {
        Want { root: root.clone(), place: vec![], key: TOP, size, detail: 4.0, opened: HashSet::new(), tags: HashMap::new(), live: true, fresh: false, rest: vec![] }
    }
    const SIZE: Vec2 = vec2(900.0, 560.0);
    /// Nothing leaves its folder or lies over a brother, and nothing is lost on the way.
    fn check(p: &Plan) {
        let whole = Rect::from_min_size(Pos2::ZERO, p.size);
        for (i, c) in p.cells.iter().enumerate() {
            let out = p.cells.get(c.up as usize).map_or(whole, |u| u.rect);
            assert!(out.expand(0.05).contains_rect(c.rect), "{i} {:?} is out of {out:?}", c.rect);
            assert!(c.up == NONE || (c.up as usize) < i);
        }
        let mut groups: HashMap<u32, Vec<&Cell>> = HashMap::new();
        p.cells.iter().for_each(|c| groups.entry(c.up).or_default().push(c));
        for (up, g) in &groups {
            if let Some(u) = p.cells.get(*up as usize) {
                assert_eq!(g.iter().map(|c| c.size).sum::<u64>(), u.size, "the blocks of a folder add up to it");
                assert!(!u.closed);
            }
            for (n, a) in g.iter().enumerate().take(200) {
                for b in &g[n + 1..] {
                    let o = a.rect.intersect(b.rect);
                    assert!(o.width() < 0.05 || o.height() < 0.05, "{:?} over {:?}", a.rect, b.rect);
                }
            }
        }
    }
    /// The bytes and the room of brothers go together.
    fn fair(p: &Plan) {
        let l: Vec<&Cell> = p.cells.iter().filter(|c| c.up == NONE).collect();
        let sum: u64 = l.iter().map(|c| c.size).sum();
        let area = f64::from(p.size.x * p.size.y);
        for c in l {
            let gap = 0.5f32.min(c.rect.width() / 2.0).min(c.rect.height() / 2.0);
            let (is, should) = (f64::from(c.rect.expand(gap).area()), c.size as f64 / sum as f64 * area);
            assert!((is - should).abs() < should * 0.02 + 2.0, "{is} {should}");
        }
    }
    fn sample() -> Arc<Node> {
        Arc::new(folder("D:\\", vec![
            folder("big", vec![file("a.mkv", 40_000), folder("in", vec![file("b.zip", 15_000), file("c.txt", 5_000)]), file("d.bin", 10_000)]),
            file("e.iso", 20_000),
            folder("dust", (0..5_000).map(|i| file(&format!("{i}"), 10)).collect()),
            folder("none", vec![]),
            file("tiny", 1),
        ]))
    }

    #[test]
    fn everything_has_its_place() {
        let root = sample();
        let mut w = want(&root, SIZE);
        w.rest = vec![(What::Bin, 3_000), (What::Unread, root.size() + 30_000), (What::Free, 0)];
        let p = plan(&w, &mut Order::default());
        check(&p);
        fair(&p);
        let top: Vec<_> = p.cells.iter().filter(|c| c.up == NONE).map(|c| (c.what, c.size)).collect();
        assert_eq!(top, [(What::Folder, 70_000), (What::Folder, 50_000), (What::File, 20_000), (What::Smaller, 1), (What::Bin, 3_000), (What::Unread, 30_000)]);
        let zip = (0..p.cells.len()).find(|i| p.names(*i).is_some_and(|n| n == ["big", "in", "b.zip"])).unwrap();
        assert_eq!((p.cells[zip].size, p.find(p.cells[zip].key), p.cells[zip].key), (15_000, Some(zip), key_of(&["big", "in", "b.zip"].map(String::from))));
        assert_eq!(hit(&p.cells.iter().map(|c| c.rect).collect::<Vec<_>>(), p.cells[zip].rect.center()), Some(zip));
        let more = p.cells.iter().position(|c| c.what == What::Smaller).unwrap();
        assert_eq!((p.cells[more].at, p.names(more)), (2, None)); // the file of one byte and the empty folder
        // five thousand files of the same size in a folder: one block each while they can be seen, else the folder is closed
        let dust = p.cells.iter().find(|c| c.size == 50_000).unwrap();
        assert!(!dust.closed);
        w.detail = 14.0;
        let p = plan(&w, &mut Order::default());
        let dust = p.cells.iter().find(|c| c.size == 50_000).unwrap().clone();
        assert!(dust.closed);
        w.opened.insert(dust.key);
        assert!(!plan(&w, &mut Order::default()).cells.iter().find(|c| c.key == dust.key).unwrap().closed);
    }
    /// Sizes that go up between two looks at them, as they do while it is read: nothing says more than the block it is in.
    #[test]
    fn a_folder_that_grows_meanwhile_stays_in_its_block() {
        let root = sample();
        let w = want(&root, SIZE);
        let mut o = Order::default();
        let big = root.at(&["big"]).unwrap();
        let mut m = Maker { w: &w, order: &mut o, side: 4.0, out: vec![] };
        // the block was measured when the folder had 60 % of what it has now
        m.out.push(Cell { rect: Rect::from_min_size(Pos2::ZERO, SIZE), key: 1, size: 42_000, up: NONE, at: 0, what: What::Folder, depth: 0, kind: [0; 2], tag: 0, closed: false });
        assert!(m.fill(big, 1, Rect::from_min_size(Pos2::ZERO, SIZE), 1, 0));
        let inside = |up: u32| m.out.iter().filter(|c| c.up == up).map(|c| c.size).sum::<u64>();
        assert!((41_990..=42_000).contains(&inside(0)), "{}", inside(0));
        let sub = m.out.iter().position(|c| c.what == What::Folder && c.up == 0).unwrap();
        assert!(m.out[sub].size == 12_000 && (11_990..=12_000).contains(&inside(sub as u32)), "{:?}", m.out[sub]);
    }
    #[test]
    fn small_ones_have_the_colour_of_most_of_them() {
        let list = |ext: &str, n: usize, size| (0..n).map(|i| file(&format!("{i}.{ext}"), size)).collect::<Vec<_>>();
        let root = Arc::new(folder("D:\\", [list("mp4", 60, 9), list("zip", 200, 10), vec![file("large.iso", 9_000_000)]].into_iter().flatten().collect()));
        let p = plan(&want(&root, SIZE), &mut Order::default());
        let more = p.cells.iter().find(|c| c.what == What::Smaller).unwrap();
        assert_eq!((more.at, more.kind[1]), (260, root.at(&["0.zip"]).unwrap().class() as u8));
    }
    #[test]
    fn a_folder_inside_and_places_without_room() {
        let root = sample();
        let mut w = want(&root, SIZE);
        w.place = root.find(&["big"]).unwrap();
        w.key = key_of(&["big".into()]);
        let p = plan(&w, &mut Order::default());
        check(&p);
        assert_eq!(p.names(0).unwrap()[0], "big");
        for size in [vec2(0.0, 0.0), vec2(1.0, 400.0), vec2(30.0, 10.0)] {
            w.size = size;
            check(&plan(&w, &mut Order::default()));
        }
        let none = Arc::new(folder("D:\\", vec![]));
        assert!(plan(&want(&none, SIZE), &mut Order::default()).cells.is_empty());
        let mut w = want(&none, SIZE);
        w.rest = vec![(What::Unread, 10)];
        assert_eq!(plan(&w, &mut Order::default()).cells.len(), 1);
    }
    #[test]
    fn too_many_blocks_are_put_together() {
        let root = Arc::new(folder("D:\\", (0..200).map(|d| folder(&format!("d{d}"), (0..200).map(|i| file(&format!("{i}"), 100)).collect())).collect()));
        let mut w = want(&root, vec2(4_000.0, 2_000.0));
        w.detail = 1.5;
        let p = plan(&w, &mut Order::default());
        check(&p);
        assert!(p.cells.len() <= MOST && p.cells.len() >= 200, "{}", p.cells.len());
        let root = Arc::new(folder("D:\\", (0..40_000).map(|i| file(&format!("{i}"), 100)).collect()));
        let p = plan(&want(&root, SIZE), &mut Order::default());
        assert!(p.cells.len() == 1 && p.cells[0].at == 40_000);
    }
    #[test]
    fn brothers_keep_their_order_until_one_is_three_times_larger() {
        let tree = |l: &[(&str, u64)]| Arc::new(folder("D:\\", l.iter().map(|(n, s)| file(n, *s)).collect()));
        let names = |p: &Plan| (0..p.cells.len()).filter_map(|i| Some(p.names(i)?.join(""))).collect::<Vec<_>>().join(" ");
        let mut o = Order::default();
        assert_eq!(names(&plan(&want(&tree(&[("a", 100), ("b", 300)]), SIZE), &mut o)), "b a");
        // the one that comes later goes to the end, whatever its size; nobody passes anybody while it reads
        let now = tree(&[("a", 100), ("b", 300), ("c", 5_000), ("d", 250)]);
        assert_eq!(names(&plan(&want(&now, SIZE), &mut o)), "b a c d");
        let mut w = want(&now, SIZE);
        w.live = false;
        assert_eq!(names(&plan(&w, &mut o)), "c b a d"); // d is not three times a
        assert_eq!(names(&plan(&w, &mut o)), "c b a d");
        w.fresh = true;
        assert_eq!(names(&plan(&w, &mut o)), "c b d a");
        w.fresh = false;
        assert_eq!(names(&plan(&w, &mut o)), "c b d a");
    }
    /// How far the blocks that can be pointed at went from one plan to the next, as a part of the diagonal and weighed by area, and how
    /// many of them crossed a fifth of the map.
    fn travel(a: &Plan, b: &Plan) -> (f32, usize, usize) {
        let large = |c: &&Cell| c.rect.width().min(c.rect.height()) >= 14.0;
        let was: HashMap<u64, Pos2> = a.cells.iter().filter(large).map(|c| (c.key, c.rect.center())).collect();
        let (mut far, mut area, mut long, mut seen) = (0.0, 0.0, 0, 0);
        for c in b.cells.iter().filter(large) {
            if let Some(w) = was.get(&c.key) {
                let d = w.distance(c.rect.center()) / b.size.length();
                (far, area, long, seen) = (far + d * c.rect.area(), area + c.rect.area(), long + usize::from(d > 0.2), seen + 1);
            }
        }
        (if area > 0.0 { far / area } else { 0.0 }, long, seen)
    }
    /// A drive that is being read: what is on screen moves much less than on a map that is made anew each time.
    #[test]
    fn a_map_that_grows_is_calm() {
        // the same numbers every time
        let mut seed = 7u64;
        let mut dice = move |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        let whole: Vec<Vec<(String, u64)>> = (0..24).map(|d| (0..40).map(|i| (format!("{d}-{i}"), 1 + dice(1_000) * dice(1_000) / (d + 1))).collect()).collect();
        let used: u64 = whole.iter().flatten().map(|f| f.1).sum();
        const STEPS: usize = 40;
        let read = |remember: bool| {
            let (mut o, mut last, mut far, mut jumps, mut seen) = (Order::default(), None::<Plan>, 0.0, 0, 0);
            for step in 1..=STEPS {
                // each folder comes at its time, and grows file by file
                let list: Vec<Node> = whole.iter().enumerate().filter_map(|(d, l)| {
                    let n = (step * 60 / STEPS).saturating_sub(d).min(l.len());
                    (n > 0).then(|| folder(&format!("d{d}"), l[..n].iter().map(|f| file(&f.0, f.1)).collect()))
                }).collect();
                let root = Arc::new(folder("D:\\", list));
                let mut w = want(&root, SIZE);
                w.rest = vec![(What::Unread, used)];
                if !remember {
                    o = Order::default();
                }
                let p = plan(&w, &mut o);
                check(&p);
                if let Some(l) = &last {
                    let t = travel(l, &p);
                    (far, jumps, seen) = (far + t.0 / STEPS as f32, jumps + t.1, seen + t.2);
                }
                last = Some(p);
            }
            eprintln!("mean travel {:.2} % of the diagonal, {jumps} long jumps in {seen}", far * 100.0);
            (far, jumps)
        };
        let ((calm, few), (wild, many)) = (read(true), read(false));
        assert!(calm < 0.015 && calm * 1.8 < wild && few * 5 < many, "{calm} {wild} {few} {many}");
    }
    /// Reads a real place as the page does, and says how soon there is something to see and how calm the map was.
    /// `DARKHUB_DISK`: the place; `DARKHUB_USED`: the bytes in use, when it is a whole drive.
    #[test]
    #[ignore = "reads a whole folder, and only measures"]
    fn how_calm_a_real_reading_is() {
        use std::time::{Duration, Instant};
        let place = std::env::var("DARKHUB_DISK").unwrap_or(r"D:\Workspace".into());
        let used: u64 = std::env::var("DARKHUB_USED").ok().and_then(|u| u.parse().ok()).unwrap_or(0);
        let (mut o, mut last, mut far, mut jumps, mut seen, mut first, mut slowest, mut log) = (Order::default(), None::<Plan>, vec![], 0, 0, None, Duration::ZERO, vec![]);
        let t = Instant::now();
        let s = crate::diskscan::Scan::start(std::path::Path::new(&place), || {});
        loop {
            let live = s.reading();
            let mut w = want(&s.root, vec2(1_020.0, 540.0));
            (w.detail, w.live) = (5.5, live);
            w.rest = vec![(What::Unread, used)];
            let one = Instant::now();
            let p = plan(&w, &mut o);
            slowest = slowest.max(one.elapsed());
            let go = last.as_ref().map_or((0.0, 0, 0), |l| travel(l, &p));
            (jumps, seen) = (jumps + go.1, seen + go.2);
            far.push(go.0 * 100.0);
            let named = p.cells.iter().filter(|c| c.what.item() && c.rect.width() > 60.0 && c.rect.height() > 20.0).count();
            if named >= 3 {
                first.get_or_insert(t.elapsed());
            }
            if far.len() < 30 || !live {
                log.push(format!("{:>6} ms {:>8} files {:>7.1} GB {:>5} blocks, {named:>4} with a name, travel {:.2} %", t.elapsed().as_millis(), s.root.files(), s.root.size() as f64 / 1e9, p.cells.len(), go.0 * 100.0));
            }
            last = Some(p);
            if !live {
                break;
            }
            std::thread::sleep(Duration::from_millis(if s.root.files() < 5_000 { 110 } else { 300 }));
        }
        eprintln!("{}\n{} files in {} folders in {:?}; three blocks with names after {first:?}; {} plans, the slowest {slowest:?}, mean travel {:.2} %, {jumps} long jumps in {seen}", log.join("\n"), s.root.files(), s.root.dirs(), t.elapsed(), far.len(), far.iter().sum::<f32>() / far.len() as f32);
    }
    #[test]
    fn blocks_glide_from_where_they_are() {
        let root = sample();
        let mut w = want(&root, SIZE);
        let mut o = Order::default();
        let a = plan(&w, &mut o);
        let at = |p: &Plan| p.cells.iter().map(|c| c.rect).collect::<Vec<_>>();
        assert!(Glide::new(&a, &at(&a), None, &a).is_none(), "the same place");
        w.rest = vec![(What::Unread, root.size() + 90_000)];
        let b = plan(&w, &mut o);
        let g = Glide::new(&a, &at(&a), None, &b).unwrap();
        let start = g.at(&b, 0.0);
        let big = b.find(key_of(&["big".into()])).unwrap();
        let is_new = |g: &Glide, i: usize| g.alpha(i, 0.0) == 0.0;
        assert_eq!((start[big], is_new(&g, big)), (a.cells[a.find(b.cells[big].key).unwrap()].rect, false));
        let new = b.cells.iter().position(|c| c.what == What::Unread).unwrap();
        assert!(is_new(&g, new) && b.cells[new].rect.contains_rect(start[new]));
        assert_eq!(g.at(&b, 1.0), at(&b));
        // one that would cross the map fades in where it goes, with all it has, and the ones that make room for it slide
        let mut far = b.clone();
        let step = vec2(700.0, 400.0);
        let dust = far.cells.iter().position(|c| c.size == 50_000).unwrap();
        far.cells[dust].rect = Rect::from_min_size(Pos2::ZERO + step, vec2(90.0, 90.0));
        let inside: Vec<usize> = (0..far.cells.len()).filter(|i| far.cells[*i].up == dust as u32).collect();
        inside.iter().for_each(|i| far.cells[*i].rect = Rect::from_min_size(Pos2::ZERO + step, Vec2::splat(9.0)));
        let g = Glide::new(&b, &at(&b), None, &far).unwrap();
        assert!(!inside.is_empty() && !is_new(&g, big) && far.cells[dust].rect.contains_rect(g.at(&far, 0.0)[dust]) && inside.iter().chain([&dust]).all(|i| is_new(&g, *i)));
        // and it fades out where it was, also with all it has
        assert!(g.gone.len() == inside.len() + 1 && g.gone.iter().all(|x| x.over == NONE && x.seen == 1.0) && (g.gone[0].rect, g.gone[0].cell.key) == (b.cells[dust].rect, b.cells[dust].key));
        // a plan that comes in the middle of that goes on from there
        let half = g.at(&far, 0.5);
        let on = Glide::new(&far, &half, Some((&g, 0.5)), &b).unwrap();
        assert!((on.gone[0].seen, on.gone[0].rect) == (0.5, b.cells[dust].rect) && on.gone.iter().any(|x| x.seen == 0.5 && x.rect == half[dust]) && on.alpha(big, 0.0) == 1.0);
        // also one for a map of another size: what is on its way out keeps its place in the picture
        let mut wide = b.clone();
        let double = |r: &mut Rect| *r = carried(*r, Rect::from_min_size(Pos2::ZERO, b.size), Rect::from_min_size(Pos2::ZERO, b.size * 2.0));
        wide.size = b.size * 2.0;
        wide.cells.iter_mut().for_each(|c| double(&mut c.rect));
        let mut now = half.clone();
        fit(&mut now, b.size, wide.size);
        let on = Glide::new(&far, &now, Some((&g, 0.5)), &wide).unwrap();
        assert_eq!((on.gone[0].rect, on.at(&wide, 0.0)[big]), (wide.cells[dust].rect, now[big]));
        // a folder that closes: what was in it goes, over the block it is now; and back
        let mut shut = b.clone();
        shut.cells.retain(|c| c.up != dust as u32);
        assert!(shut.cells[dust].key == b.cells[dust].key);
        shut.cells[dust].closed = true;
        assert!(Glide::new(&b, &at(&b), None, &shut).is_none(), "nothing moves");
        let g = Glide::new(&shut, &at(&shut), None, &b).unwrap();
        assert_eq!(g.gone.iter().map(|x| (x.over, x.cell.key)).collect::<Vec<_>>(), [(dust as u32, b.cells[dust].key)]);
        // into a folder: what it has starts where it was, and the whole picture is that folder
        w.rest.clear();
        (w.place, w.key) = (root.find(&["big"]).unwrap(), key_of(&["big".into()]));
        let c = plan(&w, &mut o);
        let g = Glide::new(&a, &at(&a), None, &c).unwrap();
        let was = a.cells[a.find(w.key).unwrap()].rect;
        assert!(g.at(&c, 0.0).iter().all(|r| was.expand(0.1).contains_rect(*r)));
        // and back: the folder covered the map
        let g = Glide::new(&c, &at(&c), None, &a).unwrap();
        assert_eq!(g.at(&a, 0.0)[a.find(w.key).unwrap()], Rect::from_min_size(Pos2::ZERO, SIZE));
    }
    #[test]
    fn arrow_keys_go_to_the_next_block_and_a_map_can_be_squeezed() {
        let cell = |x: f32, y: f32, w: f32, h: f32, depth, what| Cell { rect: Rect::from_min_size(pos2(x, y), vec2(w, h)), key: 0, size: 1, up: NONE, at: 0, what, depth, kind: [0; 2], tag: 0, closed: false };
        let cells = vec![cell(0.0, 0.0, 50.0, 50.0, 0, What::Folder), cell(2.0, 20.0, 40.0, 20.0, 1, What::File), cell(50.0, 0.0, 50.0, 20.0, 0, What::File), cell(50.0, 20.0, 50.0, 30.0, 0, What::File), cell(0.0, 50.0, 100.0, 50.0, 0, What::Unread)];
        let p = Plan { root: sample(), place: vec![], key: TOP, size: vec2(100.0, 100.0), cells };
        let go = |from, x, y| p.beside(from, vec2(x, y));
        // of the two at its right the one more in front of it; neither what is inside a block nor what is no item
        assert_eq!((go(0, 1.0, 0.0), go(3, -1.0, 0.0), go(3, 0.0, -1.0), go(2, 0.0, 1.0)), (Some(3), Some(0), Some(2), Some(3)));
        assert_eq!((go(0, 0.0, 1.0), go(0, -1.0, 0.0), go(1, 1.0, 0.0), go(9, 1.0, 0.0)), (None, None, None, None));
        let mut r = vec![p.cells[2].rect];
        fit(&mut r, p.size, vec2(50.0, 200.0));
        assert_eq!(r[0], Rect::from_min_size(pos2(25.0, 0.0), vec2(25.0, 40.0)));
    }
    /// Time of a plan and of the mesh of a large drive. `cargo test -- --ignored how_long`
    #[test]
    #[ignore = "measures, does not check"]
    fn how_long_a_large_map_takes() {
        let mut n = 0u64;
        let mut tree = |deep: u32, wide: u64| {
            fn go(deep: u32, wide: u64, n: &mut u64) -> Node {
                *n += 1;
                let me = *n;
                if deep == 0 {
                    return file(&format!("f{me}.dat"), 1 + (me * 2_654_435_761 % 4_096).pow(2));
                }
                folder(&format!("d{me}"), (0..wide).map(|_| go(deep - 1, wide, n)).collect())
            }
            go(deep, wide, &mut n)
        };
        let root = Arc::new(tree(4, 34)); // 1.3 million files
        let mut o = Order::default();
        for detail in [8.0, 4.0, 2.5] {
            let mut w = want(&root, vec2(1_020.0, 580.0));
            w.detail = detail;
            let t = std::time::Instant::now();
            let p = plan(&w, &mut o);
            let one = t.elapsed();
            let shown: Vec<Rect> = p.cells.iter().map(|c| c.rect).collect();
            let looks = Looks::new();
            let t = std::time::Instant::now();
            let m = Paint { looks: &looks, by: 0, lit: None, leaving: None }.mesh(&p, &shown, p.size, None, 1.0, Default::default());
            eprintln!("{} files, detail {detail}: {} blocks, plan {one:?}, mesh {:?} with {} vertices", root.files(), p.cells.len(), t.elapsed(), m.vertices.len());
        }
    }
}
