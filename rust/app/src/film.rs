//! Development builds only: `DARKHUB_FILM="hover:x,y;click:x,y;key:k;wait:s;idle:s"` with `--shot` plays the steps
//! with a pretend mouse and saves the frames that follow each one as `<file>-<step>-<frame>.png`.
use dh_core::motion;
use eframe::egui::{self, Context, Event, Modifiers, PointerButton, Pos2, pos2};
use std::sync::{Arc, Mutex};

const FRAMES: usize = 22;

pub struct Film {
    steps: Vec<String>,
    step: usize,
    next: f64,
    left: usize,
    held: Option<Pos2>,
    taken: Arc<Mutex<Vec<(usize, f64, Arc<egui::ColorImage>)>>>,
    pub cpu: Vec<f32>,
    /// `idle:s`: nobody asks for frames until this time; how many came anyway.
    idle: (f64, f64, u32),
}

impl Film {
    pub fn from_env(after: f64) -> Option<Self> {
        let steps = std::env::var("DARKHUB_FILM").ok()?.split(';').map(Into::into).collect();
        Some(Self { steps, step: 0, next: after, left: 0, held: None, taken: Default::default(), cpu: vec![], idle: Default::default() })
    }

    pub fn input(&mut self, ctx: &Context, raw: &mut egui::RawInput) {
        // the real mouse stays out of the film
        raw.events.retain(|e| !matches!(e, Event::PointerMoved(_) | Event::PointerButton { .. } | Event::PointerGone | Event::MouseMoved(_)));
        let now = ctx.input(|i| i.time);
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        if self.left == FRAMES - 5 && let Some(p) = self.held.take() {
            raw.events.push(button(p, false));
        }
        if self.left > 0 || now < self.next || self.step >= self.steps.len() {
            return;
        }
        let s = self.steps[self.step].clone();
        let (what, arg) = s.split_once(':').unwrap_or((&s, ""));
        let at = || arg.split_once(',').and_then(|(x, y)| Some(pos2(x.parse().ok()?, y.parse().ok()?))).unwrap_or_default();
        self.step += 1;
        self.left = FRAMES;
        self.next = now + 1.2;
        match what {
            "hover" => raw.events.push(Event::PointerMoved(at())),
            "click" => {
                raw.events.extend([Event::PointerMoved(at()), button(at(), true)]);
                self.held = Some(at());
            }
            "key" => {
                if let Some(key) = egui::Key::from_name(arg) {
                    raw.events.push(Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
                }
            }
            _ => {
                if what == "idle" {
                    self.idle = (now, now + arg.parse().unwrap_or(5.0), 0);
                }
                self.left = 0;
                self.next = now + arg.parse().unwrap_or(1.0);
            }
        }
    }

    /// True when the film is over and saved.
    pub fn frame(&mut self, ctx: &Context, file: &std::path::Path, cpu: Option<f32>) -> bool {
        motion::set(ctx, motion::Level::Full);
        let now = ctx.input(|i| i.time);
        if now < self.idle.1 {
            self.idle.2 += 1;
            ctx.request_repaint_after_secs((self.idle.1 - now) as f32);
            return false;
        }
        ctx.request_repaint();
        if self.left > 0 {
            self.left -= 1;
            self.cpu.extend(cpu);
            let (step, time, taken) = (self.step, ctx.input(|i| i.time), self.taken.clone());
            ctx.request_screenshot(move |i| taken.lock().expect("not poisoned").push((step, time, i)));
            return false;
        }
        if self.step < self.steps.len() || ctx.input(|i| i.time) < self.next {
            return false;
        }
        let all = self.taken.lock().expect("not poisoned");
        let mut n = (0, 0);
        for (step, time, i) in all.iter() {
            n = if n.0 == *step { (*step, n.1 + 1) } else { (*step, 0) };
            let f = file.with_extension("").display().to_string();
            image::save_buffer(format!("{f}-{step}-{:02}.png", n.1), i.as_raw(), i.width() as u32, i.height() as u32, image::ColorType::Rgba8).expect("the picture is saved");
            println!("{step} {:02} {time:.3}", n.1);
        }
        self.cpu.sort_by(f32::total_cmp);
        let at = |p: f32| self.cpu.get((self.cpu.len() as f32 * p) as usize).map_or(0.0, |v| v * 1000.0);
        if self.idle.2 > 0 {
            println!("idle: {:.1} frames a second", f64::from(self.idle.2) / (self.idle.1 - self.idle.0));
        }
        println!("cpu ms: median {:.1}, 95% {:.1}, worst {:.1}", at(0.5), at(0.95), at(0.999));
        true
    }
}
