//! Development builds only: `DARKHUB_FILM="hover:x,y;click:x,y;key:k;wait:s;idle:s"` with `--shot` plays the steps
//! with a pretend mouse and saves the frames that follow each one as `<file>-<step>-<frame>.png`.
//! Without `--shot` the whole app runs as for a user (its watchers, tray, hotkeys) and nothing is saved: with
//! `page:id` steps it prints how long the frames of each page took. Give it another `APPDATA`.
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
    /// `page:id`: what to open next.
    pub go: Option<String>,
    trace: Option<Trace>,
}

/// Every frame of a run: page, when it started, milliseconds in our code, in egui's (last frame), and since the last one ended.
struct Trace {
    birth: std::time::Instant,
    end: std::time::Instant,
    rows: Vec<(String, f32, f32, f32, f32)>,
    page: String,
}

impl Film {
    /// Called when the app has drawn a frame that started at `began`.
    pub fn trace(&mut self, page: &str, began: std::time::Instant, cpu: Option<f32>) {
        let Some(t) = &mut self.trace else { return };
        let ms = |d: std::time::Duration| d.as_secs_f32() * 1000.0;
        let row = (page.to_string(), ms(began - t.birth), ms(began.elapsed()), cpu.unwrap_or(0.0) * 1000.0, ms(began.saturating_duration_since(t.end)));
        if t.page != page || row.2 > 12.0 || row.3 > 20.0 {
            println!("{:>8.0} ms  {page:<14} ours {:>6.1}  frame before {:>6.1}  gap {:>6.1}", row.1, row.2, row.3, row.4);
        }
        t.page = page.into();
        t.rows.push(row);
        t.end = std::time::Instant::now();
    }
    fn report(&self) {
        let Some(t) = &self.trace else { return };
        let mut pages: Vec<&str> = vec![];
        for r in &t.rows {
            if !pages.contains(&r.0.as_str()) {
                pages.push(&r.0);
            }
        }
        println!("{:<14} {:>6} {:>22} {:>22}", "page", "frames", "ours med/95%/worst", "egui med/95%/worst");
        for p in pages {
            let col = |f: fn(&(String, f32, f32, f32, f32)) -> f32| {
                let mut v: Vec<f32> = t.rows.iter().filter(|r| r.0 == p).map(f).collect();
                v.sort_by(f32::total_cmp);
                let at = |q: f32| v[((v.len() - 1) as f32 * q) as usize];
                (v.len(), format!("{:.1}/{:.1}/{:.1}", at(0.5), at(0.95), at(1.0)))
            };
            println!("{p:<14} {:>6} {:>22} {:>22}", col(|r| r.2).0, col(|r| r.2).1, col(|r| r.3).1);
        }
    }
}

impl Film {
    pub fn from_env(after: f64) -> Option<Self> {
        let steps = std::env::var("DARKHUB_FILM").ok()?.split(';').map(Into::into).collect();
        Some(Self { steps, step: 0, next: after, left: 0, held: None, taken: Default::default(), cpu: vec![], idle: Default::default(), go: None, trace: None })
    }
    /// The app as a user gets it; `birth`: when the process began.
    pub fn live(birth: std::time::Instant) -> Option<Self> {
        Some(Self { trace: Some(Trace { birth, end: std::time::Instant::now(), rows: vec![], page: String::new() }), ..Self::from_env(0.0)? })
    }

    pub fn input(&mut self, ctx: &Context, raw: &mut egui::RawInput) {
        // the real mouse stays out of the film
        raw.events.retain(|e| !matches!(e, Event::PointerMoved(_) | Event::PointerButton { .. } | Event::PointerGone | Event::MouseMoved(_)));
        raw.focused = true;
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
            "menu" => {
                let b = |pressed| Event::PointerButton { pos: at(), button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
                raw.events.extend([Event::PointerMoved(at()), b(true), b(false)]);
            }
            "double" => {
                raw.events.extend([Event::PointerMoved(at()), button(at(), true), button(at(), false), button(at(), true), button(at(), false)]);
            }
            // the side buttons of the mouse: `side:back`, `side:next`
            "side" => {
                let b = |pressed| Event::PointerButton { pos: pos2(600.0, 300.0), button: if arg == "next" { PointerButton::Extra2 } else { PointerButton::Extra1 }, pressed, modifiers: Modifiers::NONE };
                raw.events.extend([Event::PointerMoved(pos2(600.0, 300.0)), b(true), b(false)]);
            }
            "text" => raw.events.push(Event::Text(arg.into())),
            "key" => {
                if let Some(key) = egui::Key::from_name(arg) {
                    raw.events.push(Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
                }
            }
            "page" => {
                self.go = Some(arg.into());
                self.left = 0;
                self.next = now;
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
        if self.trace.is_some() {
            // only what the app itself asks for is drawn, as for a user
            let now = ctx.input(|i| i.time);
            ctx.request_repaint_after_secs((self.next - now).clamp(0.0, 0.5) as f32);
            self.left = 0;
            let over = self.step >= self.steps.len() && now >= self.next;
            if over {
                self.report();
            }
            return over;
        }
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
