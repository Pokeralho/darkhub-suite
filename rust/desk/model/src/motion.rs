//! Movement by springs: what is told to go somewhere else on the way there goes on with the speed it has, and nothing jumps.
//! The place is worked out from the time that went by, so it takes as long on a screen of 60 Hz as on one of 240.

/// How a spring moves. `time`: about how long it takes, in seconds. `calm`: 1 never goes past its goal, less goes a little.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Feel {
    pub time: f32,
    pub calm: f32,
}
const fn feel(time: f32) -> Feel {
    Feel { time, calm: 1.0 }
}
/// Light under the mouse: there at once, gone a little later.
pub const LIT: Feel = feel(0.08);
pub const UNLIT: Feel = feel(0.15);
/// Something that slides to another place.
pub const SLIDE: Feel = feel(0.2);
/// The icons that grow under the mouse, the mouse they follow, and the way back.
pub const WAKE: Feel = feel(0.22);
pub const FOLLOW: Feel = feel(0.09);
pub const REST: Feel = feel(0.34);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spring {
    pub x: f32,
    /// For each second.
    pub v: f32,
}
impl Spring {
    pub fn at(x: f32) -> Self {
        Self { x, v: 0.0 }
    }
    /// `dt` seconds later. Closer than `near` it is there. True: still on the way.
    pub fn step(&mut self, to: f32, f: Feel, dt: f32, near: f32) -> bool {
        let (d, v, w) = (self.x - to, self.v, std::f32::consts::TAU / f.time.max(0.001));
        let (d, v) = if f.calm >= 1.0 {
            let (c, e) = (v + w * d, (-w * dt).exp());
            ((d + c * dt) * e, (v - w * c * dt) * e)
        } else {
            let (a, r) = (f.calm * w, w * (1.0 - f.calm * f.calm).sqrt());
            let ((s, c), e) = ((r * dt).sin_cos(), (-a * dt).exp());
            (e * (d * c + (v + a * d) / r * s), e * (v * c - (a * v + w * w * d) / r * s))
        };
        if d.abs() < near && v.abs() < near * w {
            *self = Self::at(to);
            return false;
        }
        *self = Self { x: to + d, v };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Frames to arrive, and the furthest it went.
    fn run(hz: f32, f: Feel) -> (f32, f32) {
        let (mut s, mut n, mut top) = (Spring::default(), 0.0, 0.0f32);
        while s.step(1.0, f, 1.0 / hz, 0.01) {
            n += 1.0;
            top = top.max(s.x);
        }
        (n / hz, top)
    }
    #[test]
    fn as_long_on_any_screen() {
        for f in [LIT, UNLIT, SLIDE, WAKE, FOLLOW, REST, Feel { time: 0.36, calm: 0.72 }] {
            let all = [60.0, 75.0, 144.0, 165.0, 240.0].map(|hz| run(hz, f));
            assert!(all.iter().all(|x| (x.0 - all[4].0).abs() <= 1.0 / 60.0), "{f:?} {all:?}");
            assert!(all.iter().all(|x| if f.calm >= 1.0 { x.1 <= 1.0 } else { x.1 > 1.0 && x.1 < 1.08 }), "{f:?} {all:?}");
        }
    }
    #[test]
    fn a_change_of_mind_keeps_the_speed() {
        let mut s = Spring::default();
        for _ in 0..12 {
            s.step(1.0, WAKE, 1.0 / 240.0, 0.001);
        }
        let was = s;
        s.step(0.0, WAKE, 1.0 / 10_000.0, 0.001);
        assert!(was.v > 1.0 && (s.v - was.v).abs() < was.v * 0.05 && (s.x - was.x).abs() < 0.01, "{was:?} {s:?}");
        while s.step(0.0, WAKE, 1.0 / 240.0, 0.001) {}
        assert_eq!(s, Spring::at(0.0));
    }
}
