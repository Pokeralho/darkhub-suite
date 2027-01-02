//! Our Alt+Tab: the windows of every monitor, live, on the monitor in use. `key` hears the keys and the panel never takes the
//! keyboard: a game or a menu under it does not notice, and Esc leaves everything as it was. Nothing moves when it opens, as it
//! is used hundreds of times a day; only the light slides from one window to the next.
use super::kit::{Box4, Face, Ink, Lit, Side, lit};
use super::*;

/// A quick tap goes to the window before without showing anything.
const HOLD: Duration = Duration::from_millis(90);
const PAD: f32 = 16.0;
const GAP: f32 = 6.0;
/// Around the picture of a window, and the line with its name.
const IN: f32 = 8.0;
const HEAD: f32 = 30.0;
/// The tallest picture, the smallest one, and the narrowest that still has room for a name.
const TALL: f32 = 190.0;
const LOW: f32 = 26.0;
const NARROW: f32 = 104.0;

pub struct Switch {
    pub list: Vec<apps::Win>,
    pub cells: Vec<Box4>,
    pub chosen: usize,
    /// The light on the chosen one, on its way.
    pub light: [Spring; 4],
    /// Who was in front, and when the keys were pressed.
    front: HWND,
    since: Instant,
}
impl Switch {
    pub fn new(list: Vec<apps::Win>, chosen: usize, front: HWND) -> Self {
        Self { list, cells: vec![], chosen, light: Default::default(), front, since: Instant::now() }
    }
    /// Finds the places. `shapes`: how wide each window is for its height. What it needs comes back.
    pub fn place(&mut self, shapes: &[f32], room: [f32; 2]) -> [f32; 2] {
        let (cells, size) = layout(shapes, room);
        self.list.truncate(cells.len());
        self.chosen = self.chosen.min(cells.len().saturating_sub(1));
        self.light = cells.get(self.chosen).copied().unwrap_or_default().map(Spring::at);
        self.cells = cells;
        size
    }
    fn go(&mut self, what: usize) {
        let n = self.list.len().max(1);
        self.chosen = match what {
            key::BACK | key::LEFT => (self.chosen + n - 1) % n,
            key::UP | key::DOWN => next_line(&self.cells, self.chosen, what == key::DOWN),
            _ => (self.chosen + 1) % n,
        };
    }
}
/// The picture of the window `n`, in its cell.
fn inner([l, t, r, b]: Box4) -> Box4 {
    [l + IN, t + HEAD, r - IN, b - IN]
}
/// Lines of windows, each as wide as it is, all as tall as fits: with many of them they shrink until none is left out.
/// shortcut: past some eighty windows on the smallest screen the oldest ones have no place; scroll if anybody gets there.
pub fn layout(shapes: &[f32], [w, h]: [f32; 2]) -> (Vec<Box4>, [f32; 2]) {
    let [wide, high] = [w * 0.92 - 2.0 * PAD, h * 0.88 - 2.0 * PAD];
    let split = |tall: f32, wide: f32| {
        let mut lines: Vec<Vec<f32>> = vec![];
        for s in shapes {
            let c = (tall * s).clamp(NARROW, (tall * 2.4).max(NARROW)).min(wide - 2.0 * IN) + 2.0 * IN;
            match lines.last_mut() {
                Some(l) if l.iter().sum::<f32>() + l.len() as f32 * GAP + c <= wide => l.push(c),
                _ => lines.push(vec![c]),
            }
        }
        lines
    };
    let mut tall = TALL.min(high - HEAD - IN);
    loop {
        let last = tall <= LOW;
        let line = HEAD + tall + IN;
        let fit = ((high + GAP) / (line + GAP)).floor().max(1.0) as usize;
        let mut lines = split(tall, wide);
        if lines.len() > fit && !last {
            tall = (tall * 0.95).max(LOW);
            continue;
        }
        // the same lines, as even as they can be: not five windows over two
        let mut less = wide - 16.0;
        while lines.len() > 1 && lines.len() <= fit && less > NARROW * 2.0 {
            let l = split(tall, less);
            if l.len() > lines.len() {
                break;
            }
            (lines, less) = (l, less - 16.0);
        }
        lines.truncate(fit);
        let long = |l: &[f32]| l.iter().sum::<f32>() + (l.len().max(1) - 1) as f32 * GAP;
        let most = lines.iter().map(|l| long(l)).fold(0.0, f32::max);
        let mut cells = vec![];
        for (n, l) in lines.iter().enumerate() {
            let (mut x, y) = (PAD + (most - long(l)) / 2.0, PAD + n as f32 * (line + GAP));
            for c in l {
                cells.push([x, y, x + c, y + line]);
                x += c + GAP;
            }
        }
        return (cells, [most + 2.0 * PAD, lines.len() as f32 * (line + GAP) - GAP + 2.0 * PAD]);
    }
}
/// The one over or under this one, the nearest in the next line; itself when there is none.
fn next_line(cells: &[Box4], n: usize, down: bool) -> usize {
    let Some(c) = cells.get(n) else { return n };
    let far = |b: &Box4| ((b[1] - c[1]).abs(), ((b[0] + b[2]) - (c[0] + c[2])).abs());
    cells.iter().enumerate().filter(|(_, b)| if down { b[1] > c[1] } else { b[1] < c[1] }).min_by(|a, b| far(a.1).partial_cmp(&far(b.1)).unwrap_or(std::cmp::Ordering::Equal)).map_or(n, |x| x.0)
}
/// The last ones used first and the minimized ones at the end, as Windows has them.
fn order(l: &mut [apps::Win], used: &[isize], down: impl Fn(isize) -> bool) {
    l.sort_by_key(|w| (down(w.h), used.iter().position(|u| *u == w.h).unwrap_or(usize::MAX)));
}
/// How wide a window is for its height, also of a minimized one.
fn shape(h: isize, screen: [i32; 4]) -> f32 {
    let (h, mut r) = (HWND(h as _), RECT::default());
    unsafe {
        if IsIconic(h).as_bool() {
            let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            let _ = GetWindowPlacement(h, &mut p);
            r = if p.flags.contains(WPF_RESTORETOMAXIMIZED) { RECT { left: screen[0], top: screen[1], right: screen[2], bottom: screen[3] } } else { p.rcNormalPosition };
        } else {
            let _ = GetWindowRect(h, &mut r);
        }
    }
    if r.right <= r.left || r.bottom <= r.top { 16.0 / 9.0 } else { (r.right - r.left) as f32 / (r.bottom - r.top) as f32 }
}
/// Who reads the screen aloud only knows the one of Windows.
fn read_aloud() -> bool {
    let mut on = BOOL::default();
    unsafe { SystemParametersInfoW(SPI_GETSCREENREADER, 0, Some((&raw mut on).cast()), Default::default()) }.is_ok() && on.as_bool()
}

impl View {
    pub(super) fn switcher(&self, w: f32, h: f32, hot: Lit, hits: &mut Vec<Hit<Act>>) {
        let (k, Some(s)) = (&self.kit, &self.switch) else { return };
        self.panel([0.0, 0.0, w, h], 16.0, 1.0);
        let b = s.light.map(|x| x.x);
        k.fill(b, 11.0, k.ink(Ink::Raised), 1.0);
        k.edge(b, 11.0, k.ink(Ink::Corona), 1.0);
        k.edge([b[0] + 1.0, b[1] + 1.0, b[2] - 1.0, b[3] - 1.0], 10.0, k.ink(Ink::Corona), 0.6);
        for (n, (win, c)) in s.list.iter().zip(&s.cells).enumerate() {
            let over = lit(hot, hits.len()).max(lit(hot, hits.len() + 1));
            if n != s.chosen && over > 0.0 {
                k.fill(*c, 11.0, k.ink(Ink::Raised), 0.6 * over);
            }
            let face = |at: Box4, a: f32| {
                let middle = [(at[0] + at[2]) / 2.0, (at[1] + at[3]) / 2.0];
                match apps::drawing(&win.exe).filter(|_| self.config.tinted) {
                    Some(d) => k.icon(d, middle, (at[2] - at[0]).round(), k.ink(Ink::Corona)),
                    None if k.picture(&win.key, at, 0.0, a) => {}
                    None => k.icon("AppWindow", middle, (at[2] - at[0]).round(), k.ink(Ink::Muted)),
                }
            };
            face([c[0] + IN + 2.0, c[1] + 7.0, c[0] + IN + 18.0, c[1] + 23.0], 1.0);
            let ink = k.ink(if n == s.chosen { Ink::Strong } else { Ink::Text });
            k.text(&win.title, Face::Medium, 12.0, ink, [c[0] + IN + 25.0, c[1] + 7.0, c[2] - IN - if over > 0.0 { 22.0 } else { 0.0 }, c[1] + HEAD], Side::Start);
            // under the picture that Windows draws: a window minimized since before has none
            let i = inner(*c);
            k.fill(i, 4.0, k.ink(Ink::Ground), 1.0);
            let size = ((i[3] - i[1]) * 0.4).clamp(16.0, 48.0) / 2.0;
            let m = [(i[0] + i[2]) / 2.0, (i[1] + i[3]) / 2.0];
            face([m[0] - size, m[1] - size, m[0] + size, m[1] + size], 1.0);
            hits.push(Hit { at: *c, act: Act::Window(win.h), tip: String::new() });
            let x = [c[2] - 28.0, c[1] + 3.0, c[2] - 4.0, c[1] + 27.0];
            if over > 0.0 {
                k.icon("X", [(x[0] + x[2]) / 2.0, (x[1] + x[3]) / 2.0], 13.0, k.ink(if lit(hot, hits.len()) > 0.5 { Ink::Bad } else { Ink::Muted }));
            }
            hits.push(Hit { at: x, act: Act::Shut(win.h), tip: self.tx("Fechar", "Close").into() });
        }
    }
}

impl Shell {
    /// If the keys are for ours. A game with the screen only for itself keeps the one of Windows, which knows how to take it out.
    pub(super) fn switches(&self) -> bool {
        self.view.config.switcher && self.bars() && !(self.full && win::exclusive()) && !read_aloud()
    }
    /// Who is in front is the last one used. A dialog counts for the window it belongs to.
    pub(super) fn used(&mut self, front: HWND, open: &[apps::Win]) {
        let there = |h: HWND| open.iter().any(|w| w.h == h.0 as isize);
        let h = if there(front) { front } else { unsafe { GetAncestor(front, GA_ROOTOWNER) } };
        if there(h) && self.used.first() != Some(&(h.0 as isize)) {
            self.used.retain(|u| *u != h.0 as isize && there(HWND(*u as _)));
            self.used.insert(0, h.0 as isize);
        }
    }
    pub(super) fn switch(&mut self, what: usize) {
        // who hears the keys waits for this before it takes them again: with us stuck they are of Windows
        self.key[3].store(self.switches(), Relaxed);
        match what {
            key::NEXT | key::BACK if self.view.switch.is_none() => self.begin(what == key::BACK),
            key::GO => {
                let Some(s) = self.end_switch() else { return };
                if let Some(w) = s.list.get(s.chosen).filter(|w| w.h != s.front.0 as isize) {
                    apps::nudge();
                    apps::show(w.h);
                }
            }
            key::AWAY => _ = self.end_switch(),
            key::SHUT => {
                if let Some(w) = self.view.switch.as_ref().and_then(|s| s.list.get(s.chosen)) {
                    apps::close(w.h);
                }
            }
            _ => {
                let _ = self.show_switch(false); // up and down need to know where each one is
                if let Some(s) = &mut self.view.switch {
                    s.go(what);
                }
            }
        }
    }
    fn begin(&mut self, back: bool) {
        self.close_pop();
        let front = unsafe { GetForegroundWindow() };
        let mut list = self.open.look();
        self.used(front, &list);
        order(&mut list, &self.used, |h| unsafe { IsIconic(HWND(h as _)) }.as_bool());
        let Some(last) = list.len().checked_sub(1) else { return };
        // with the desktop in front the first one is already another
        let front = self.used.first().filter(|u| **u == front.0 as isize || unsafe { GetAncestor(front, GA_ROOTOWNER) }.0 as isize == **u).map_or(front, |u| HWND(*u as _));
        let chosen = if back { last } else { usize::from(list[0].h == front.0 as isize).min(last) };
        self.view.switch = Some(Switch::new(list, chosen, front));
    }
    pub(super) fn end_switch(&mut self) -> Option<Switch> {
        self.panes.retain(|p| !matches!(p.part, Part::Switch | Part::Tip));
        self.view.switch.take()
    }
    /// A window that closed leaves the panel, and the panel leaves when another window came to the front by itself.
    pub(super) fn switch_again(&mut self, front: HWND, open: &[apps::Win]) {
        let Some(s) = &mut self.view.switch else { return };
        let was = s.list.len();
        s.list.retain(|w| open.iter().any(|o| o.h == w.h));
        if s.list.is_empty() || front != s.front && open.iter().any(|w| w.h == front.0 as isize) && s.list.iter().any(|w| w.h == s.front.0 as isize) {
            self.end_switch();
        } else if s.list.len() != was {
            s.chosen = s.chosen.min(s.list.len() - 1);
            if !s.cells.is_empty() {
                let _ = self.show_switch(true);
            }
        }
    }
    fn show_switch(&mut self, again: bool) -> R<()> {
        let there = self.panes.iter().any(|p| p.part == Part::Switch);
        let Some(s) = self.view.switch.as_mut().filter(|_| again || !there) else { return Ok(()) };
        // where the person is looking
        let (mut r, mut c) = (RECT::default(), POINT::default());
        let _ = unsafe { GetCursorPos(&mut c) };
        let by = if s.list.iter().any(|w| w.h == s.front.0 as isize) && unsafe { GetWindowRect(s.front, &mut r) }.is_ok() { [r.left, r.top, r.right, r.bottom] } else { [c.x, c.y, c.x, c.y] };
        let Some((m, k)) = nearest(&self.monitors, by) else { return Ok(()) };
        let shapes: Vec<f32> = s.list.iter().map(|w| shape(w.h, m.at)).collect();
        let [mw, mh] = [m.at[2] - m.at[0], m.at[3] - m.at[1]];
        let [w, h] = s.place(&shapes, [mw as f32 / k, mh as f32 / k]).map(|x| (x * k).ceil() as i32);
        let (x, y) = (m.at[0] + (mw - w) / 2, m.at[1] + (mh - h) / 2);
        for w in &s.list {
            if self.asked.insert(w.key.clone()) {
                let _ = self.ask.send((w.key.clone(), w.exe.clone(), w.exe.clone()));
            }
        }
        let boxes: Vec<(isize, Box4)> = s.list.iter().zip(&s.cells).map(|(w, c)| (w.h, inner(*c).map(|x| x * k))).collect();
        let mut p = self.pane(Part::Switch, [x, y, x + w, y + h], k)?;
        p.born = p.born.checked_sub(Duration::from_secs(1)).unwrap_or(p.born); // it is there at once
        p.shown = true;
        for (h, [l, t, r, b]) in boxes {
            p.live(h, [l, t, r - l, b - t]);
        }
        let _ = unsafe { ShowWindow(p.h, SW_SHOWNA) };
        self.panes.retain(|p| !matches!(p.part, Part::Switch | Part::Tip));
        self.panes.push(p);
        Ok(())
    }
    /// Opens it when the keys are held for long enough, and takes the light to the chosen one. True: still on the way.
    pub(super) fn slide(&mut self, dt: f32) -> bool {
        let Some(s) = &mut self.view.switch else { return false };
        if s.cells.is_empty() {
            if s.since.elapsed() < HOLD {
                return true;
            }
            if self.show_switch(false).is_err() {
                self.view.switch = None;
            }
            return true;
        }
        let Some(to) = s.cells.get(s.chosen).copied() else { return false };
        if s.light.iter().zip(to).all(|(l, to)| l.x == to) {
            return false;
        }
        let mut moving = false;
        for (l, to) in s.light.iter_mut().zip(to) {
            if self.calm {
                *l = Spring::at(to);
            } else {
                moving |= l.step(to, motion::SLIDE, dt, 0.2);
            }
        }
        self.dirty(|p| *p == Part::Switch);
        moving
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_window_has_a_place() {
        for (size, k) in [([2560.0, 1440.0], 1.0), ([1080.0, 1920.0], 1.25), ([1366.0, 768.0], 1.0), ([1366.0, 768.0], 1.5), ([1280.0, 720.0], 2.0), ([3440.0, 1440.0], 1.0)] {
            let room = size.map(|x: f32| x / k);
            for n in [1, 2, 3, 7, 15, 24, 40] {
                let shapes: Vec<f32> = (0..n).map(|n| [1.78, 0.5, 1.3, 4.0, 1.0][n % 5]).collect();
                let (l, [w, h]) = layout(&shapes, room);
                // letters twice as big on the smallest screen leave room for fewer
                assert!(l.len() == n || k >= 1.5 && l.len() >= 9, "{size:?} {k} {n}: {}", l.len());
                assert!(w <= room[0] && h <= room[1], "{size:?} {k} {n}: {w} {h}");
                for (i, a) in l.iter().enumerate() {
                    assert!(a[0] >= PAD - 0.1 && a[1] >= PAD - 0.1 && a[2] <= w - PAD + 0.1 && a[3] <= h - PAD + 0.1, "{a:?}");
                    assert!(l[i + 1..].iter().all(|b| a[2] <= b[0] || b[2] <= a[0] || a[3] <= b[1] || b[3] <= a[1]), "one over another");
                }
            }
        }
        assert!(layout(&[1.78; 3], [2560.0, 1440.0]).0[0][3] > layout(&[1.78; 40], [2560.0, 1440.0]).0[0][3], "many of them are smaller");
    }
    #[test]
    fn the_keys_go_around_and_between_the_lines() {
        let win = |h| apps::Win { h, key: String::new(), exe: String::new(), title: String::new() };
        let mut s = Switch::new((0..9).map(win).collect(), 1, HWND::default());
        s.place(&[1.78; 9], [1366.0, 768.0]);
        let line = s.cells.iter().filter(|c| c[1] == s.cells[0][1]).count();
        assert!((2..9).contains(&line));
        s.go(key::DOWN);
        assert_eq!(s.chosen, line + 1);
        s.go(key::UP);
        s.go(key::UP);
        assert_eq!(s.chosen, 1);
        s.go(key::BACK);
        s.go(key::LEFT);
        assert_eq!(s.chosen, 8);
        s.go(key::NEXT);
        assert_eq!(s.chosen, 0);
        // the last one used, the one before it, the others as they are, the minimized ones
        let mut l: Vec<_> = (1..=5).map(win).collect();
        order(&mut l, &[4, 2, 5], |h| h == 2);
        assert_eq!(l.iter().map(|w| w.h).collect::<Vec<_>>(), [4, 5, 1, 3, 2]);
    }
}
