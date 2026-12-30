//! GPU benchmark and stress test. The shipped engine renders in its own window and answers over JSON lines; the scene,
//! the proof contract and the score formula are the ones of docs/GPU_BENCHMARK.md.
use crate::fsx::{self, Res, fail};
use crate::say::{Say, fill, settle};
use base64::Engine as _;
use dh_core::i18n::I18n;
use dh_core::sensors::{Gpu, Sensors, Snapshot};
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::chart::{self, Line, Look};
use dh_core::history::Metric;
use dh_core::{Cx, motion, proc, settings};
use eframe::egui::{self, Align2, Color32, RichText, Sense, Stroke, Ui, UiBuilder, pos2, vec2};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SCENE_VERSION: u32 = 1;
const WARM_MS: u64 = 3000;
const SEGMENT_MS: u64 = 6000;
const LOOP_MS: u64 = 30_000;
const CHECK_FRAME: u32 = 240;
const STABLE: f64 = 97.0;

// ------------------------------------------------------------------- numbers
pub fn frame_us(b64: &str) -> Vec<u32> {
    base64::engine::general_purpose::STANDARD.decode(b64).unwrap_or_default().chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}
/// Frames per second, average frame time and the average of the worst 1 %.
pub fn frame_stats(us: &[u32]) -> Value {
    let mut v: Vec<f64> = us.iter().filter(|x| **x > 0).map(|x| *x as f64).collect();
    if v.is_empty() {
        return json!({ "frames": 0, "fps": 0, "avgMs": 0, "low1": 0 });
    }
    let (n, total) = (v.len(), v.iter().sum::<f64>());
    v.sort_by(|a, b| b.total_cmp(a));
    let k = (n / 100).max(1);
    json!({ "frames": n, "fps": n as f64 / (total / 1e6), "avgMs": total / n as f64 / 1000.0, "low1": 1e6 / (v[..k].iter().sum::<f64>() / k as f64) })
}
/// Without ray tracing there is no total: the two are never mixed.
pub fn score(raster: f64, rt: Option<f64>) -> Value {
    let a = (raster * 10.0).round();
    let b = rt.map(|r| (r * 10.0).round());
    json!({ "raster": a, "rt": b, "total": b.map(|b| (a * b).sqrt().round()) })
}
/// Control panel settings away from the driver's default.
pub fn driver_flags(v: &Value) -> Vec<String> {
    let Some(s) = v["settings"].as_object().filter(|_| v["ok"] == true) else { return vec!["driver_unaudited".into()] };
    let mut l: Vec<String> = s.iter().filter(|(_, x)| x["state"] == "set" && (x["default"].is_null() || x["value"] != x["default"])).map(|(k, _)| format!("driver_{k}")).collect();
    l.sort();
    l
}

#[derive(Clone, Copy, Default)]
struct Sample {
    clock: Option<f32>,
    temp: Option<f32>,
    load: Option<f32>,
    power: Option<f32>,
}
fn mean(v: impl Iterator<Item = Option<f32>>) -> Option<f64> {
    let v: Vec<f64> = v.flatten().map(f64::from).collect();
    (!v.is_empty()).then(|| (v.iter().sum::<f64>() / v.len() as f64 * 10.0).round() / 10.0)
}
fn top(v: impl Iterator<Item = Option<f32>>) -> Option<f64> {
    v.flatten().map(f64::from).reduce(f64::max)
}
fn summary(s: &[Sample]) -> Value {
    json!({
        "samples": s.len(),
        "gpuClockAvg": mean(s.iter().map(|x| x.clock)), "gpuClockMax": top(s.iter().map(|x| x.clock)),
        "gpuTempAvg": mean(s.iter().map(|x| x.temp)), "gpuTempMax": top(s.iter().map(|x| x.temp)),
        "gpuPowerAvg": mean(s.iter().map(|x| x.power)), "gpuLoadAvg": mean(s.iter().map(|x| x.load)),
    })
}

/// Which test each loop runs.
pub fn plan(minutes: u64, load: &str, dxr: bool) -> Vec<&'static str> {
    let t: &[&'static str] = if !dxr || load == "raster" { &["raster"] } else if load == "rt" { &["rt"] } else { &["raster", "rt"] };
    (0..(minutes * 60_000 / LOOP_MS).max(1) as usize).map(|i| t[i % t.len()]).collect()
}

/// Verdict of a stress run. Frame rate that moves while the clock holds is another program using the card, not a bad card.
pub fn verdict(loops: &[Value], stop: Option<&str>, planned: usize, limit: f32) -> Value {
    let of = |test: &str, k: &str| -> Vec<f64> { loops.iter().filter(|l| l["test"] == test).filter_map(|l| l[k].as_f64()).collect() };
    let (mut stable, mut drop) = (None::<f64>, None::<f64>);
    for t in ["raster", "rt"] {
        let f: Vec<f64> = of(t, "fps").into_iter().filter(|x| *x > 0.0).collect();
        if f.len() >= 2 {
            let p = f.iter().copied().fold(f64::MAX, f64::min) / f.iter().copied().fold(0.0, f64::max) * 100.0;
            stable = Some(stable.map_or(p, |s| s.min(p)));
        }
        let c = of(t, "clock");
        if c.len() >= 2 {
            let n = (c.len() / 4).max(1);
            let avg = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
            let (a, b) = (avg(&c[..n]), avg(&c[c.len() - n..]));
            if a > 0.0 {
                drop = Some(drop.unwrap_or(0.0).max((a - b) / a * 100.0));
            }
        }
    }
    let r1 = |x: f64| (x * 10.0).round() / 10.0;
    let (stable, drop) = (stable.map(r1), drop.map(r1));
    let errors = loops.iter().filter(|l| !l["error"].is_null()).count();
    let mut why = vec![];
    if let Some(s) = stop.filter(|s| ["device_lost", "engine_crashed"].contains(s)) {
        why.push(s);
    }
    if errors > 0 {
        why.push("errors");
    }
    let moved = stable.is_some_and(|s| s < STABLE);
    let others = moved && drop.is_some_and(|d| d < 2.0);
    // a run cut short did not reach the steady part: its loops are not compared
    if moved && !others && stop.is_none() && loops.len() >= planned {
        why.push("fps_unstable");
    }
    let temps: Vec<f64> = loops.iter().filter_map(|l| l["tempMax"].as_f64()).collect();
    let watts: Vec<f64> = loops.iter().filter_map(|l| l["power"].as_f64()).collect();
    let v = if !why.is_empty() { "fail" } else if stop == Some("temp_limit") { "stopped" } else if stop.is_some() || loops.is_empty() || loops.len() < planned { "cancelled" } else if others { "inconclusive" } else { "pass" };
    json!({
        "verdict": v, "reasons": why, "stop": stop, "errors": errors, "tempLimit": limit, "planned": planned, "completed": loops.len(),
        "stability": stable, "clockDrop": drop, "throttled": drop.is_some_and(|d| d >= 5.0),
        "tempStart": temps.first(), "tempMax": temps.iter().copied().reduce(f64::max),
        "powerAvg": (!watts.is_empty()).then(|| r1(watts.iter().sum::<f64>() / watts.len() as f64)),
        "noTempSensor": !loops.is_empty() && temps.is_empty(),
    })
}
fn device_lost(m: &str) -> bool {
    let l = m.to_lowercase();
    ["0x887a0005", "0x887a0006", "0x887a0007", "0x887a0020"].iter().any(|c| l.contains(c)) || (l.contains("device") && ["removed", "hung", "reset"].iter().any(|w| l.contains(w)))
}

// -------------------------------------------------------------------- engine
#[derive(Default, Clone)]
struct Live {
    /// warm, run
    phase: &'static str,
    test: &'static str,
    at: usize,
    of: usize,
    fps: Option<f64>,
    now: Sample,
    loops: Vec<Value>,
}
/// What the engine process and the screen share.
#[derive(Clone)]
struct Link {
    live: Arc<Mutex<Live>>,
    stop: Arc<AtomicBool>,
    ctx: egui::Context,
}
impl Link {
    fn set(&self, f: impl FnOnce(&mut Live)) {
        f(&mut self.live.lock().unwrap_or_else(|e| e.into_inner()));
        self.ctx.request_repaint();
    }
}

/// Why a run ended before its end.
#[derive(Debug, PartialEq)]
enum End {
    Cancelled,
    Hot,
    /// The temperature stopped coming in the middle: the limit that was asked for would hold nothing back
    Blind,
    Crashed,
    /// Windows draws with the processor: a score would say nothing about a card, and one frame can take minutes
    NoCard,
    Error(String),
}
struct Engine {
    child: Child,
    _group: Option<proc::Group>,
    input: ChildStdin,
    lines: Receiver<String>,
    link: Link,
    sensors: Sensors,
    adapter: String,
    samples: Vec<Sample>,
    next: Instant,
    limit: Option<f32>,
    /// When the card last said its temperature.
    felt: Option<Instant>,
}
/// Seconds without the temperature of the card, or without any reading, that still are only a slow answer.
const BLIND: u64 = 15;
/// The card of the test among the ones that are read. Another card is not a stand-in: its temperature says nothing of this one.
fn card<'a>(s: &'a Snapshot, adapter: &str) -> Option<&'a Gpu> {
    if adapter.is_empty() {
        return s.main_gpu();
    }
    let near = |g: &&Gpu| !g.name.is_empty() && (g.name.contains(adapter) || adapter.contains(&g.name));
    s.gpus.iter().find(|g| g.name == adapter).or_else(|| s.gpus.iter().find(near)).or_else(|| s.gpus.first().filter(|_| s.gpus.len() == 1))
}
/// Whether this reading ends the test. `felt`: how long ago the temperature last came, none if it never did.
fn too_much(temp: Option<f32>, limit: Option<f32>, felt: Option<Duration>) -> Option<End> {
    let limit = limit?;
    match temp {
        Some(t) => (t >= limit).then_some(End::Hot),
        None => felt.is_some_and(|f| f.as_secs() >= BLIND).then_some(End::Blind),
    }
}
impl Engine {
    fn start(link: Link, sensors: Sensors, limit: Option<f32>) -> Res<Self> {
        let exe = fsx::shipped(&["DarkHub.GpuBench.exe"])?;
        let mut child = proc::hidden(exe).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        let (tx, lines) = channel();
        let out = child.stdout.take().expect("piped");
        std::thread::spawn(move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
        let input = child.stdin.take().expect("piped");
        Ok(Self { _group: proc::Group::new(&child), child, input, lines, link, sensors, adapter: String::new(), samples: vec![], next: Instant::now(), limit, felt: None })
    }
    fn sample(&mut self) -> Option<End> {
        if Instant::now() < self.next {
            return None;
        }
        self.next = Instant::now() + Duration::from_secs(1);
        dh_core::sensors::every_second();
        // the sensors may stop too: what they left behind is not a reading of now
        let last = self.sensors.shared.lock().unwrap_or_else(|e| e.into_inner()).1.span().map(|s| s.1);
        let s = if last.is_some_and(|l| self.sensors.now() - l < BLIND as f64) { self.sensors.snapshot() } else { Snapshot::default() };
        let x = card(&s, &self.adapter).map(|g| Sample { clock: g.clock, temp: g.temp, load: g.load, power: g.power });
        self.samples.extend(x);
        let x = x.unwrap_or_default();
        self.link.set(|l| l.now = x);
        if x.temp.is_some() {
            self.felt = Some(Instant::now());
        }
        too_much(x.temp, self.limit, self.felt.map(|f| f.elapsed()))
    }
    /// The next answer. Sensors are read and the stop button is watched while waiting.
    fn next(&mut self) -> Result<Value, End> {
        loop {
            if self.link.stop.load(Relaxed) {
                return Err(End::Cancelled);
            }
            if let Some(e) = self.sample() {
                return Err(e);
            }
            let l = match self.lines.recv_timeout(Duration::from_millis(200)) {
                Ok(l) => l,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return Err(End::Crashed),
            };
            let Ok(v) = serde_json::from_str::<Value>(&l) else { continue };
            match v["type"].as_str() {
                Some("tick") => self.link.set(|l| l.fps = v["fps"].as_f64()),
                // its window was closed
                Some("aborted") => return Err(End::Cancelled),
                Some("error") => return Err(End::Error(v["error"].as_str().unwrap_or("").into())),
                _ => return Ok(v),
            }
        }
    }
    fn ask(&mut self, v: Value) -> Result<Value, End> {
        writeln!(self.input, "{v}").and_then(|()| self.input.flush()).map_err(|_| End::Crashed)?;
        self.next()
    }
    fn ready(&mut self) -> Result<Value, End> {
        let r = self.next()?;
        self.adapter = r["adapter"].as_str().unwrap_or("").into();
        if software(&r) { Err(End::NoCard) } else { Ok(r) }
    }
    fn segment(&mut self, test: &str, seed: u32, index: i64, ms: u64) -> Result<Vec<u32>, End> {
        let v = self.ask(json!({ "cmd": "segment", "test": test, "seed": seed, "index": index, "ms": ms }))?;
        Ok(frame_us(v["frameUs"].as_str().unwrap_or("")))
    }
}
impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
/// Microsoft's own renderer (vendor 1414) is what is left without a card or its driver.
fn software(ready: &Value) -> bool {
    ready["vendorId"] == 0x1414
}
fn seed() -> u32 {
    let mut b = [0; 4];
    let _ = getrandom::fill(&mut b);
    u32::from_le_bytes(b)
}
fn gpu_info(r: &Value) -> Value {
    json!({ "name": r["adapter"], "vendorId": r["vendorId"], "deviceId": r["deviceId"], "vramMb": r["vramMb"], "driver": r["driver"], "dxr": r["dxr"] })
}
fn why(e: End) -> fsx::Fail {
    match e {
        End::Cancelled | End::Hot | End::Blind => fail("Cancelado.", "Cancelled."),
        End::Crashed => fail("O motor do teste fechou sozinho.", "The test engine closed by itself."),
        End::NoCard => fail("O Windows não encontrou uma placa de vídeo com driver, então o teste não mediria nada. Instale o driver da placa e tente de novo.", "Windows found no graphics card with a driver, so the test would measure nothing. Install the card's driver and try again."),
        End::Error(e) if e == "dxr_unsupported" => fail("Esta placa de vídeo não faz ray tracing. Escolha a carga de rasterização.", "This graphics card does not do ray tracing. Choose the rasterization load."),
        End::Error(e) if device_lost(&e) => fail("O driver perdeu a placa de vídeo durante o teste. Costuma indicar overclock instável, fonte ou driver.", "The driver lost the graphics card during the test. It usually points to an unstable overclock, power supply or driver."),
        End::Error(e) => fail("O motor do teste falhou. Atualize o driver da placa de vídeo e tente de novo. Detalhe técnico:", "The test engine failed. Update the graphics driver and try again. Technical detail:").with(e),
    }
}

fn bench(link: Link, sensors: Sensors, quick: bool, label: String) -> Res<Value> {
    let mut e = Engine::start(link.clone(), sensors, None)?;
    let ready = e.ready().map_err(why)?;
    let tests: &[&'static str] = if ready["dxr"] == true { &["raster", "rt"] } else { &["raster"] };
    for t in tests {
        link.set(|l| (l.phase, l.test) = ("warm", t));
        e.segment(t, seed(), -1, WARM_MS).map_err(why)?;
    }
    let each = if quick { 1 } else { 3 };
    let mut us = [vec![], vec![]];
    for (i, t) in tests.iter().enumerate() {
        for n in 0..each {
            link.set(|l| (l.phase, l.test, l.at, l.of) = ("run", t, i * each + n + 1, tests.len() * each));
            us[i].extend(e.segment(t, seed(), n as i64, SEGMENT_MS).map_err(why)?);
        }
    }
    let driver = match e.ask(json!({ "cmd": "driver" })) {
        Err(End::Cancelled) => return Err(why(End::Cancelled)), // also at the last moment: who cancels gets no result
        r => r.unwrap_or_default(),
    };
    let raster = frame_stats(&us[0]);
    let mut stats = json!({ "raster": raster });
    let rt = (tests.len() > 1).then(|| frame_stats(&us[1]));
    if let Some(r) = &rt {
        stats["rt"] = r.clone();
    }
    let f = |v: &Value| v["fps"].as_f64().unwrap_or(0.0);
    if f(&raster) == 0.0 || rt.as_ref().is_some_and(|r| f(r) == 0.0) {
        return Err(fail("O motor não devolveu nenhum quadro medido.", "The engine returned no measured frame."));
    }
    let at = fsx::now_ms();
    Ok(json!({
        "id": format!("g{at}"), "at": at, "label": label, "quick": quick, "sceneVersion": SCENE_VERSION, "status": "local", "flags": [],
        "score": score(f(&raster), rt.as_ref().map(f)), "stats": stats, "gpu": gpu_info(&ready), "sensors": summary(&e.samples), "driver": driver_flags(&driver),
    }))
}

/// Holds full load and draws one fixed frame after each loop: hot or cold, it must come out the same.
fn stress(link: Link, sensors: Sensors, minutes: u64, load: &'static str, limit: f32) -> Res<Value> {
    let mut e = Engine::start(link.clone(), sensors, Some(limit))?;
    let ready = e.ready().map_err(why)?;
    let dxr = ready["dxr"] == true;
    if load == "rt" && !dxr {
        return Err(why(End::Error("dxr_unsupported".into())));
    }
    let load = if dxr { load } else { "raster" };
    let todo = plan(minutes, load, dxr);
    let seed = seed();
    let mut loops: Vec<Value> = vec![];
    let mut go = || -> Result<(), End> {
        let print = |e: &mut Engine, t: &str| e.ask(json!({ "cmd": "fingerprint", "test": t, "seed": seed, "frame": CHECK_FRAME }));
        let mut good = vec![];
        for t in ["raster", "rt"].into_iter().filter(|t| todo.contains(t)) {
            link.set(|l| (l.phase, l.test, l.at, l.of) = ("warm", t, 0, todo.len()));
            e.segment(t, seed, -1, WARM_MS)?;
            good.push((t, print(&mut e, t)?));
        }
        for (i, t) in todo.iter().enumerate() {
            link.set(|l| (l.phase, l.test, l.at) = ("run", t, i + 1));
            let from = e.samples.len();
            let s = frame_stats(&e.segment(t, seed, i as i64, LOOP_MS)?);
            let now = print(&mut e, t)?;
            let was = &good.iter().find(|g| g.0 == *t).expect("made above").1;
            let w = summary(&e.samples[from..]);
            let error = if now["ids"] != was["ids"] { Some("ids") } else if now["image"] != was["image"] { Some("image") } else { None };
            loops.push(json!({ "index": i, "test": t, "fps": s["fps"], "low1": s["low1"], "clock": w["gpuClockAvg"], "tempMax": w["gpuTempMax"], "power": w["gpuPowerAvg"], "error": error }));
            link.set(|l| l.loops = loops.clone());
        }
        Ok(())
    };
    let stop = match go() {
        Ok(()) => None,
        Err(End::Cancelled) if loops.is_empty() => return Err(why(End::Cancelled)), // nothing measured, nothing to keep
        Err(End::Cancelled) => Some("cancelled"),
        Err(End::Hot) => Some("temp_limit"),
        Err(End::Blind) => Some("sensor_lost"),
        Err(End::Crashed) => Some("engine_crashed"),
        Err(End::Error(m)) if device_lost(&m) => Some("device_lost"),
        Err(x) => return Err(why(x)),
    };
    let at = fsx::now_ms();
    Ok(json!({ "id": format!("s{at}"), "at": at, "minutes": minutes, "load": load, "gpu": gpu_info(&ready), "summary": verdict(&loops, stop, todo.len(), limit), "loops": loops }))
}

// -------------------------------------------------------------------- screen
fn stored(name: &str) -> Vec<Value> {
    if settings::data_dir().join(format!("{name}.json")).is_file() {
        return settings::load(name);
    }
    // first time: the results of the Electron edition, read only
    std::fs::read(settings::electron_dir().join(format!("{name}.json"))).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub struct Page {
    tab: u8,
    lists: Option<[Vec<Value>; 2]>,
    load: Job<[Vec<Value>; 2]>,
    label: String,
    quick: bool,
    minutes: u64,
    kind: &'static str,
    limit: f32,
    work: Job<Res<Value>>,
    /// The running job is the stress test.
    hot: bool,
    link: Option<Link>,
    /// The result whose details are open, of each kind.
    open: [String; 2],
    delete: Option<(usize, String)>,
    written: Job<Res<()>>,
    /// The lists that changed while another one was being written.
    unwritten: [bool; 2],
    say: Say,
}
const FILES: [&str; 2] = ["gpubench", "gpubench-stress"];
impl Default for Page {
    fn default() -> Self {
        Self { tab: 0, lists: None, load: Job::default(), label: String::new(), quick: false, minutes: 10, kind: "alternate", limit: 95.0, work: Job::default(), hot: false, link: None, open: Default::default(), delete: None, written: Job::default(), unwritten: Default::default(), say: Say::default() }
    }
}

impl dh_core::Page for Page {
    fn open_tab(&mut self, id: &str) {
        self.tab = (id == "stress") as u8;
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        self.work.running().then(|| (t.tx("Testando", "Testing").into(), P.ok))
    }
    /// A result that arrived while another page was on the screen is not on the disk yet.
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        // nor is what was being written: the thread may not have had its time
        let mut again = if self.written.running() { [true; 2] } else { self.unwritten };
        let lists = self.lists.as_mut()?;
        if let Some(Ok(Ok(v))) = self.work.poll() {
            let k = self.hot as usize;
            lists[k].insert(0, v);
            lists[k].truncate([50, 20][k]);
            again[k] = true;
        }
        let lists = std::mem::take(lists);
        again.contains(&true).then(|| Box::new(move || (0..2).filter(|k| again[*k]).for_each(|k| drop(settings::save(FILES[k], &lists[k])))) as Box<dyn FnOnce() + Send>)
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        ui::head(ui, t, |_| {});
        if self.lists.is_none() && !self.load.running() {
            self.load.start(ui.ctx(), || [stored("gpubench"), stored("gpubench-stress")]);
        }
        if let Some(r) = self.load.poll() {
            self.lists = Some(r.unwrap_or_default());
            self.newest();
        }
        if let Some(r) = self.work.poll() {
            let asked = self.link.take().is_some_and(|l| l.stop.load(Relaxed));
            match settle(r) {
                Ok(v) => {
                    let k = self.hot as usize;
                    let l = &mut self.lists.get_or_insert_default()[k];
                    l.insert(0, v);
                    l.truncate([50, 20][k]);
                    if k == 0 {
                        self.label.clear();
                    }
                    self.newest();
                    self.save(ui.ctx(), k);
                }
                Err(_) if asked => {} // the person stopped it: nothing to tell
                Err(e) => self.say.bad(t, &e),
            }
        }
        if let Some(Err(e)) = self.written.poll().map(settle) {
            self.say.bad(t, &e);
        }
        if !self.written.running() && let Some(k) = self.unwritten.iter().position(|u| *u) {
            self.save(ui.ctx(), k);
        }
        let busy = self.work.running();
        ui.add_enabled_ui(!busy, |ui| ui::tabs_with(ui, &mut self.tab, &[(0, "Gauge", "Benchmark"), (1, "Flame", t.t("stress.title"))]));
        self.say.show(ui);
        if busy {
            self.running(ui, cx);
        } else if self.tab == 0 {
            self.bench(ui, cx);
        } else {
            self.stress(ui, cx);
        }
        if let Some((k, id)) = self.delete.clone() {
            if let Some(yes) = ui::confirm(ui.ctx(), t, "gpu-delete", t.t("gpubench.confirmDelete"), t.tx("Isso não pode ser desfeito.", "This cannot be undone."), t.t("gpubench.delete")) {
                self.delete = None;
                if yes {
                    if let Some(l) = &mut self.lists {
                        l[k].retain(|r| r["id"] != id.as_str());
                    }
                    self.save(ui.ctx(), k);
                }
            }
        }
    }
}

fn n(t: &I18n, v: &Value, digits: usize, unit: &str) -> String {
    v.as_f64().map_or("--".into(), |x| format!("{}{unit}", t.num(x, digits)))
}
fn opt(t: &I18n, v: Option<f32>, unit: &str) -> String {
    v.map_or("--".into(), |x| format!("{}{unit}", t.num(f64::from(x), 0)))
}
fn test_name<'a>(t: &'a I18n, id: &str) -> &'a str {
    t.t(if id == "rt" { "gpubench.rt" } else { "gpubench.raster" })
}
fn driver_text(t: &I18n, v: &Value) -> Option<String> {
    let l: Vec<&str> = v.as_array()?.iter().filter_map(Value::as_str).collect();
    if l.is_empty() {
        return None;
    }
    if l == ["driver_unaudited"] {
        return Some(t.t("gpubench.driver.unaudited").into());
    }
    Some(format!("{}: {}", t.t("gpubench.driver.changed"), l.iter().map(|x| x.trim_start_matches("driver_").replace('_', " ")).collect::<Vec<_>>().join(", ")))
}
/// The points of a result, and whether they are of rasterization alone.
fn points(r: &Value) -> (f64, bool) {
    let total = r["score"]["total"].as_f64();
    (total.or(r["score"]["raster"].as_f64()).unwrap_or(0.0), total.is_none())
}
/// Only results of the same kind stand next to each other: with ray tracing or without, the same scene, and as long. A quick
/// test ends before the card is hot, and gets points that a full one does not.
fn sort(r: &Value) -> (bool, u64, bool) {
    (points(r).1, r["sceneVersion"].as_u64().unwrap_or(1), r["quick"] == true)
}
/// How each result stands next to the best one of its kind, 0..1, in the order of the list.
fn shares(l: &[Value]) -> Vec<f64> {
    l.iter().map(|r| {
        let best = l.iter().filter(|x| sort(x) == sort(r)).map(|x| points(x).0).fold(0.0, f64::max);
        if best > 0.0 { points(r).0 / best } else { 0.0 }
    }).collect()
}

impl Page {
    /// The last result of each kind is the one that is open.
    fn newest(&mut self) {
        let l = self.lists.as_ref();
        self.open = [0, 1].map(|k| l.and_then(|l| l[k].first()).and_then(|r| r["id"].as_str()).unwrap_or("").into());
    }
    /// On a thread: a slow disk must not hold the window. One at a time, so that the last list is the one that stays.
    fn save(&mut self, ctx: &egui::Context, k: usize) {
        self.unwritten[k] = self.lists.is_some();
        if self.written.running() || !self.unwritten[k] {
            return;
        }
        self.unwritten[k] = false;
        let l = self.lists.as_ref().expect("checked above")[k].clone();
        self.written.start(ctx, move || Ok(settings::save(FILES[k], &l)?));
    }
    fn begin(&mut self, ui: &Ui, cx: &Cx, hot: bool) {
        self.say.clear();
        self.hot = hot;
        let link = Link { live: Arc::default(), stop: Arc::default(), ctx: ui.ctx().clone() };
        self.link = Some(link.clone());
        let (s, quick, label, m, k, lim) = (cx.sensors.clone(), self.quick, self.label.trim().to_string(), self.minutes, self.kind, self.limit);
        self.work.start(ui.ctx(), move || {
            let _busy = proc::Busy::new("o teste da placa de vídeo", "the graphics card test");
            if hot { stress(link, s, m, k, lim) } else { bench(link, s, quick, label) }
        });
    }
    fn running(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let Some(k) = &self.link else { return };
        let l = k.live.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let done = if l.phase == "run" && l.of > 0 { (l.at.saturating_sub(1)) as f32 / l.of as f32 } else { 0.0 };
        let fps = l.fps.map_or("--".into(), |f| t.num(f, 0));
        stage(ui, 268.0, &fps, "FPS", done, true, |ui| {
            let phase = match (l.phase, self.hot) {
                ("", _) => t.t("gpubench.preparing").to_string(),
                ("warm", true) => t.t("stress.warming").to_string(),
                ("warm", false) => t.t("gpubench.phase.warm").to_string(),
                (_, true) => fill(t.t("stress.loop"), &[("a", &l.at.to_string()), ("b", &l.of.to_string())]),
                _ => format!("{} {} {} {}", t.tx("Trecho", "Part"), l.at, t.tx("de", "of"), l.of),
            };
            ui.label(RichText::new(phase).font(theme::display(20.0)).color(P.strong));
            ui.label(RichText::new(if l.test.is_empty() { "" } else { test_name(t, l.test) }).color(P.soft));
            ui.add_space(6.0);
            let hot = self.hot && l.now.temp.is_some_and(|x| x >= self.limit - 5.0);
            numbers(ui, &[
                ("Thermometer", opt(t, l.now.temp, " °C"), t.tx("Temperatura", "Temperature"), if hot { P.bad } else { P.strong }),
                ("Activity", opt(t, l.now.clock, " MHz"), "Clock", P.strong),
                ("Zap", opt(t, l.now.power, " W"), t.tx("Consumo", "Power"), P.strong),
            ]);
            ui.add_space(8.0);
            if ui::danger(ui, t.t(if self.hot { "stress.stop" } else { "gpubench.cancel" }), !k.stop.load(Relaxed)).clicked() {
                k.stop.store(true, Relaxed);
            }
            ui::help(ui, t.tx("O teste aparece em uma janela própria. Fechar aquela janela cancela.", "The test shows in its own window. Closing that window cancels it."));
        });
        let limit = self.hot.then_some(self.limit);
        ui.add_space(2.0);
        let known = !cx.sensors.shared.lock().unwrap_or_else(|e| e.into_inner()).1.window(Metric::GpuTemp, 0.0).is_empty();
        // a card that does not tell its temperature has no line to draw
        if known {
            ui::card(ui, |ui| {
                ui::section(ui, t.tx("Temperatura da placa", "Card temperature"));
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 130.0), Sense::hover());
                let seconds = if self.hot { 600.0 } else { 120.0 };
                let now = cx.sensors.now();
                let samples = cx.sensors.shared.lock().unwrap_or_else(|e| e.into_inner()).1.window(Metric::GpuTemp, now - seconds - 2.0);
                chart::paint(ui, r, &resp, t, &Look { now, seconds, least: Some(80.0), limit, axis: seconds > 120.0, say: &|v| opt(t, Some(v), " °C") }, &[Line { samples, tint: theme::part::heat() }]);
            });
        }
        if self.hot && !l.loops.is_empty() {
            ui::card(ui, |ui| cycles(ui, t, &l.loops, l.of));
        }
    }
    fn bench(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let ready = self.lists.is_some();
        let list = self.lists.as_ref().map(|l| l[0].clone()).unwrap_or_default();
        let shares = shares(&list);
        let last = list.first();
        let (text, line) = last.map_or(("--".into(), t.tx("nenhum teste ainda", "no test yet")), |r| {
            let (p, only) = points(r);
            (t.num(p, 0), if only { t.tx("só rasterização", "rasterization only") } else { t.tx("pontos", "points") })
        });
        let mut go = false;
        stage(ui, 268.0, &text, line, shares.first().map_or(0.0, |s| *s as f32), false, |ui| {
            let s = cx.sensors.snapshot();
            let card = s.main_gpu().map(|g| g.name.clone()).unwrap_or_default();
            ui.add(egui::Label::new(RichText::new(if card.is_empty() { t.tx("Sua placa de vídeo", "Your graphics card") } else { &card }).font(theme::display(20.0)).color(P.strong)).truncate());
            ui.label(RichText::new(t.tx("Rasterização e ray tracing em 2560×1440, a mesma carga em qualquer PC", "Rasterization and ray tracing at 2560×1440, the same load on any PC")).size(12.5).color(P.muted));
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui::choice(ui, &mut self.quick, false, (ui::icon_image("Layers", 15.0, P.soft), t.tx("Completo", "Full"))).on_hover_text(t.tx("Três trechos de cada teste, cerca de 1 minuto", "Three parts of each test, about 1 minute"));
                ui::choice(ui, &mut self.quick, true, (ui::icon_image("Zap", 15.0, P.soft), t.tx("Rápido", "Quick"))).on_hover_text(t.t("gpubench.quick"));
                ui.add_space(6.0);
                let r = ui.add(egui::TextEdit::singleline(&mut self.label).hint_text(t.t("bench.labelPh")).char_limit(80).desired_width(ui.available_width().min(250.0)));
                r.ctx.accesskit_node_builder(r.id, |n| n.set_label(t.tx("Nome do teste", "Name of the test")));
            });
            ui.add_space(6.0);
            go = ui::play(ui, t.tx("Iniciar teste", "Start the test"), ready).clicked();
            ui.add_space(2.0);
            ui::help(ui, t.tx("Abre em janela própria. Feche jogos e navegadores antes: tudo que usa a placa reduz a pontuação.", "Opens in its own window. Close games and browsers first: anything using the card lowers the score."));
        });
        if go {
            self.begin(ui, cx, false);
        }
        if !ready {
            return drop(ui::skeleton(ui, vec2(ui.available_width(), 160.0)));
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui::section(ui, t.t("gpubench.history"));
            ui::at_right(ui, |ui| ui::help(ui, t.tx("Nada é enviado: o ranking online ainda não está no ar.", "Nothing is sent: the online ranking is not up yet.")));
        });
        if list.is_empty() {
            return ui::card(ui, |ui| ui::empty(ui, "Gauge", t.t("gpubench.empty"), t.tx("O primeiro resultado vira a régua dos próximos.", "The first result becomes the yardstick of the next ones."), |_| {}));
        }
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            for (r, share) in list.iter().zip(shares) {
                let id = r["id"].as_str().unwrap_or("");
                let on = self.open[0] == id;
                let many = list.iter().filter(|x| sort(x) == sort(r)).count() > 1;
                let hit = self.result(ui, t, r, share, on, many);
                if hit {
                    self.open[0] = if on { String::new() } else { id.into() };
                }
                if on {
                    ui.push_id(id, |ui| details(ui, t, r));
                }
            }
        });
    }
    /// One result on the scale of the best one. `many`: there are others of its kind. True: clicked.
    fn result(&mut self, ui: &mut Ui, t: &I18n, r: &Value, share: f64, on: bool, many: bool) -> bool {
        let id = r["id"].as_str().unwrap_or("");
        let (points, only) = points(r);
        let when = fsx::when(t, r["at"].as_i64().unwrap_or(0));
        let label = r["label"].as_str().filter(|x| !x.is_empty());
        let title = label.unwrap_or(&when).to_string();
        let line = [label.map(|_| when.as_str()), r["gpu"]["name"].as_str(), (r["quick"] == true).then(|| t.t("bench.quickShort")), (sort(r).1 != u64::from(SCENE_VERSION)).then(|| t.tx("outra versão do teste", "another version of the test"))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let tint = ui::here(ui.ctx()).tint;
        ui::row(ui, id, &format!("{} {title}. {line}", t.num(points, 0)), on, 58.0, |ui| {
            ui::at_right(ui, |ui| {
                let c = ui.cursor().right_center() - vec2(8.0, 0.0);
                ui::chevron(ui, c, if on { 1.0 } else { 0.0 }, P.soft);
                ui.add_space(24.0);
                if ui::icon_button(ui, "Trash2", t.t("gpubench.delete")).clicked() {
                    self.delete = Some((0, id.into()));
                }
                if only {
                    ui::badge(ui, t.t("gpubench.raster"), P.soft);
                }
                if many && share >= 1.0 {
                    ui::badge(ui, t.tx("recorde", "best"), P.ok);
                } else if many {
                    ui.label(RichText::new(format!("{} %", t.num((share - 1.0) * 100.0, 1))).size(12.5).color(P.soft)).on_hover_text(t.tx("Em relação ao melhor resultado do mesmo tipo", "Next to the best result of the same kind"));
                }
            });
            let (p, _) = ui.allocate_exact_size(vec2(84.0, 40.0), Sense::hover());
            ui.painter().text(p.left_center(), Align2::LEFT_CENTER, t.num(points, 0), theme::display(21.0), if on { P.strong } else { P.text });
            let (b, _) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::hover());
            let g = ui::text_in(ui, &title, theme::medium(13.0), P.text, b.width(), 1);
            let title_wide = g.size().x;
            ui.painter().galley(b.min + vec2(0.0, 5.0), g, P.text);
            if b.width() - title_wide > 80.0 {
                let g = ui::text_in(ui, &line, egui::FontId::proportional(12.0), P.muted, b.width() - title_wide - 12.0, 1);
                ui.painter().galley(b.min + vec2(title_wide + 12.0, 6.0), g, P.muted);
            }
            let track = egui::Rect::from_min_size(b.min + vec2(0.0, 31.0), vec2(b.width(), 7.0));
            ui.painter().rect_filled(track, 4, P.line);
            let grown = motion::grow(ui.ctx(), ui.scope_id().with(("bar", id)), motion::SLOW);
            ui.painter().rect_filled(track.with_max_x(track.left() + (track.width() * share as f32 * grown).max(7.0)), 4, tint.gamma_multiply(if on { 1.0 } else { 0.55 }));
        }).clicked()
    }
    fn stress(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let ready = self.lists.is_some();
        let list = self.lists.as_ref().map(|l| l[1].clone()).unwrap_or_default();
        let sensors = cx.sensors.snapshot();
        let gpu = sensors.main_gpu();
        let temp = gpu.and_then(|g| g.temp);
        let mut go = false;
        stage(ui, 306.0, &opt(t, temp, "°"), t.tx("a placa agora", "the card now"), temp.map_or(0.0, |x| x / 100.0), false, |ui| {
            ui.spacing_mut().item_spacing.y = 7.0;
            ui.horizontal(|ui| {
                ui.label(RichText::new(t.tx("Ela aguenta carga total?", "Does it hold under full load?")).font(theme::display(20.0)).color(P.strong));
                ui::tip(ui, t.t("stress.help"));
            });
            line(ui, t.t("stress.duration"), |ui| for m in [5, 10, 20, 60] {
                ui::choice(ui, &mut self.minutes, m, fill(t.t("stress.minutes"), &[("n", &m.to_string())]));
            });
            line(ui, t.t("stress.load"), |ui| for (k, l) in [("alternate", "stress.load.alternate"), ("raster", "stress.load.raster"), ("rt", "stress.load.rt")] {
                ui::choice(ui, &mut self.kind, k, t.t(l));
            });
            line(ui, t.t("stress.limit"), |ui| for d in [80.0, 85.0, 90.0, 95.0] {
                ui::choice(ui, &mut self.limit, d, format!("{d} °C"));
            });
            ui.add_space(3.0);
            go = ui::play(ui, t.t("stress.start"), ready).clicked();
            ui.horizontal_top(|ui| {
                ui::icon(ui, "AlertTriangle", 15.0, P.warn);
                ui.add(egui::Label::new(RichText::new(t.t("stress.warn")).size(12.5).color(P.warn)).wrap());
            });
        });
        if gpu.is_some_and(|g| g.temp.is_none()) {
            ui::notice(ui, P.warn, t.tx("Sem leitura de temperatura nesta placa: o limite de parada não funciona. Acompanhe por outro programa.", "This card's temperature cannot be read: the stop limit does not work. Watch it with another program."));
        }
        if go {
            self.begin(ui, cx, true);
        }
        if !ready {
            return drop(ui::skeleton(ui, vec2(ui.available_width(), 160.0)));
        }
        if list.is_empty() {
            return;
        }
        ui.add_space(4.0);
        ui::section(ui, t.tx("Testes neste PC", "Tests on this PC"));
        for r in &list {
            self.outcome(ui, t, r);
        }
    }
    /// One stress test: the verdict first, and what it is made of when it is open.
    fn outcome(&mut self, ui: &mut Ui, t: &I18n, r: &Value) {
        let (id, s) = (r["id"].as_str().unwrap_or(""), &r["summary"]);
        let on = self.open[1] == id;
        let v = s["verdict"].as_str().unwrap_or("cancelled");
        let (icon, color) = match v {
            "pass" => ("ShieldCheck", P.ok),
            "fail" => ("XCircle", P.bad),
            "inconclusive" | "stopped" => ("AlertTriangle", P.warn),
            _ => ("Ban", P.muted),
        };
        ui::card(ui, |ui| {
            let title = t.t(&format!("stress.verdict.{v}")).to_string();
            let line = format!("{} · {} · {}", fsx::when(t, r["at"].as_i64().unwrap_or(0)), fill(t.t("stress.minutes"), &[("n", &r["minutes"].to_string())]), r["gpu"]["name"].as_str().unwrap_or("--"));
            let hit = ui::row(ui, id, &title, false, 46.0, |ui| {
                ui::at_right(ui, |ui| {
                    let c = ui.cursor().right_center() - vec2(8.0, 0.0);
                    ui::chevron(ui, c, if on { 1.0 } else { 0.0 }, P.soft);
                    ui.add_space(24.0);
                    if ui::icon_button(ui, "Trash2", t.t("gpubench.delete")).clicked() {
                        self.delete = Some((1, id.into()));
                    }
                });
                ui::icon(ui, icon, 24.0, color);
                ui.add_space(4.0);
                ui::lines(ui, &title, &line);
            });
            if hit.clicked() {
                self.open[1] = if on { String::new() } else { id.into() };
            }
            if !on {
                return;
            }
            let mut say = |s: &str| _ = ui.add(egui::Label::new(RichText::new(s).color(P.text)).wrap());
            for w in s["reasons"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                say(&fill(t.t(&format!("stress.reason.{w}")), &[("n", &s["errors"].to_string())]));
            }
            if v == "inconclusive" {
                say(t.t("stress.inconclusive"));
            }
            if s["throttled"] == true {
                say(&fill(t.t("stress.throttled"), &[("n", &n(t, &s["clockDrop"], 1, ""))]));
            }
            if s["stop"] == "sensor_lost" {
                say(t.tx("A placa parou de informar a temperatura no meio do teste. Sem ela o limite não protege, então o teste parou.", "The card stopped reporting its temperature in the middle of the test. Without it the limit protects nothing, so the test stopped."));
            }
            if s["noTempSensor"] == true {
                ui::notice(ui, P.warn, t.t("stress.noTemp"));
            }
            ui.add_space(4.0);
            numbers(ui, &[
                ("Gauge", n(t, &s["stability"], 1, " %"), t.t("stress.stability"), P.strong),
                ("Bug", n(t, &s["errors"], 0, ""), t.t("stress.errors"), if s["errors"].as_f64().unwrap_or(0.0) > 0.0 { P.bad } else { P.strong }),
                ("Thermometer", n(t, &s["tempMax"], 0, " °C"), t.t("stress.tempMax"), P.strong),
                ("TrendingDown", n(t, &s["clockDrop"], 1, " %"), t.t("stress.clockDrop"), P.strong),
            ]);
            ui.add_space(6.0);
            let loops = r["loops"].as_array().cloned().unwrap_or_default();
            cycles(ui, t, &loops, loops.len());
        });
    }
}

/// The top of the page: a dial with one large number at the left, what can be done at the right. `share` lights the needles, 0..1.
fn stage(ui: &mut Ui, tall: f32, text: &str, line: &str, share: f32, live: bool, add: impl FnOnce(&mut Ui)) {
    const DISC: f32 = 84.0;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
    let (ctx, id, tint) = (ui.ctx().clone(), ui.scope_id().with("stage"), ui::here(ui.ctx()).tint);
    ui.painter().add(ui::plate(r, P.card, P.line));
    let left = r.with_max_x(r.left() + 300.0);
    let c = left.center();
    ui::glow(ui, r.shrink(1.0), c, 220.0, tint, if live { 0.18 } else { 0.10 });
    let share = motion::to(&ctx, id, share.clamp(0.0, 1.0), motion::SLOW);
    ui::engraving(ui.painter(), c, DISC + 5.0, DISC + 24.0, 130, tint.gamma_multiply(0.7), |at| {
        let turn = ((at - c).angle() + std::f32::consts::FRAC_PI_2).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
        if turn <= share { 1.0 } else { 0.16 }
    });
    let p = ui.painter();
    p.circle_filled(c, DISC, P.bg);
    ui::crescent(p, c, DISC, 4.5, -2.2, P.corona);
    p.circle_filled(c + (DISC - 1.0) * egui::Vec2::angled(0.9), 3.6, if live { P.iris } else { P.faint });
    let g = ui::text_in(ui, text, theme::display(if text.chars().count() > 5 { 32.0 } else { 42.0 }), P.strong, 2.0 * DISC - 16.0, 1);
    let l = ui::text_in(ui, line, egui::FontId::proportional(12.0), P.muted, 2.0 * DISC - 30.0, 1);
    let top = c.y - (g.size().y + l.size().y) / 2.0;
    ui.painter().galley(pos2(c.x - g.size().x / 2.0, top), g.clone(), P.strong);
    ui.painter().galley(pos2(c.x - l.size().x / 2.0, top + g.size().y - 2.0), l, P.muted);
    // the controls in the middle of the height they need
    let need = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(tall - 40.0);
    let at = egui::Rect::from_min_max(pos2(left.right() + 6.0, r.top() + ((tall - need) / 2.0).max(14.0)), r.max - vec2(22.0, 8.0));
    let mut side = ui.new_child(UiBuilder::new().max_rect(at));
    add(&mut side);
    let used = side.min_rect().height();
    if (used - need).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(id, used));
        ctx.request_discard("a height was measured");
    }
}
/// Readings next to each other: icon, value, what it is.
fn numbers(ui: &mut Ui, all: &[(&'static str, String, &str, Color32)]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(10.0, 8.0);
        for (icon, v, what, color) in all {
            let (r, resp) = ui.allocate_exact_size(vec2(128.0, 38.0), Sense::hover());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{what}: {v}")));
            ui::icon_at(ui, icon, r.left_center() + vec2(11.0, 0.0), 19.0, ui::here(ui.ctx()).tint);
            ui.painter().text(r.min + vec2(32.0, 0.0), Align2::LEFT_TOP, v, theme::display(16.0), *color);
            let g = ui::text_in(ui, what, egui::FontId::proportional(11.5), P.muted, r.width() - 32.0, 1);
            ui.painter().galley(r.min + vec2(32.0, 22.0), g, P.muted);
        }
    });
}
/// A line of choices, with its name at the left.
fn line(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        let (r, _) = ui.allocate_exact_size(vec2(76.0, 28.0), Sense::hover());
        ui.painter().text(r.left_center(), Align2::LEFT_CENTER, name, theme::medium(13.0), P.soft);
        add(ui);
    });
}
fn details(ui: &mut Ui, t: &I18n, r: &Value) {
    egui::Frame::new().inner_margin(egui::Margin { left: 12, right: 12, top: 8, bottom: 12 }).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        ui::grid(ui, 300.0, 2, |ui, i| {
            let k = ["raster", "rt"][i];
            let s = &r["stats"][k];
            let (a, _) = ui.allocate_exact_size(vec2(ui.available_width(), 74.0), Sense::hover());
            ui.painter().rect(a, 10, P.bg, Stroke::new(1.0, P.line), egui::StrokeKind::Inside);
            let p = ui.painter();
            let at = a.min + vec2(14.0, 11.0);
            p.text(at, Align2::LEFT_TOP, test_name(t, k), theme::medium(12.5), P.soft);
            if !s.is_object() {
                p.text(at + vec2(0.0, 24.0), Align2::LEFT_TOP, t.t("gpubench.noDxr"), egui::FontId::proportional(12.5), P.muted);
                return;
            }
            let g = p.layout_no_wrap(format!("{} FPS", n(t, &s["fps"], 1, "")), theme::display(20.0), P.strong);
            let wide = g.size().x;
            p.galley(at + vec2(0.0, 21.0), g, P.strong);
            p.text(at + vec2(wide + 12.0, 29.0), Align2::LEFT_TOP, format!("1% low {}  ·  {} ms", n(t, &s["low1"], 1, ""), n(t, &s["avgMs"], 2, "")), egui::FontId::proportional(12.0), P.muted);
            p.text(pos2(a.right() - 14.0, at.y), Align2::RIGHT_TOP, format!("{} {}", n(t, &r["score"][k], 0, ""), t.tx("pontos", "points")), theme::medium(12.5), P.text);
        });
        let s = &r["sensors"];
        numbers(ui, &[
            ("Activity", n(t, &s["gpuClockAvg"], 0, " MHz"), t.tx("Clock médio", "Average clock"), P.strong),
            ("Zap", n(t, &s["gpuPowerAvg"], 0, " W"), t.tx("Consumo médio", "Average power"), P.strong),
            ("Thermometer", n(t, &s["gpuTempMax"], 0, " °C"), t.t("stress.tempMax"), P.strong),
        ]);
        ui::help(ui, &format!("Driver {}", r["gpu"]["driver"].as_str().unwrap_or("--")));
        if let Some(d) = driver_text(t, &r["driver"]) {
            ui::help(ui, &d);
        }
    });
}

/// Each loop as a share of the best loop of its test; a loop with a wrong frame is marked.
fn cycles(ui: &mut Ui, t: &I18n, loops: &[Value], total: usize) {
    if loops.is_empty() {
        return;
    }
    ui.label(RichText::new(t.t("stress.chart")).font(theme::medium(12.5)).color(P.soft));
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 96.0), Sense::hover());
    let best = |test: &Value| loops.iter().filter(|l| l["test"] == *test).filter_map(|l| l["fps"].as_f64()).fold(0.0, f64::max);
    let pct: Vec<f64> = loops.iter().map(|l| if best(&l["test"]) > 0.0 { l["fps"].as_f64().unwrap_or(0.0) / best(&l["test"]) * 100.0 } else { 0.0 }).collect();
    let low = pct.iter().copied().fold(90.0, f64::min).floor();
    let y = |p: f64| r.bottom() - ((p - low) / (100.0 - low).max(1.0)) as f32 * r.height();
    let tint = ui::here(ui.ctx()).tint;
    let p = ui.painter();
    p.rect(r, 8, P.bg, Stroke::new(1.0, P.line), egui::StrokeKind::Outside);
    let w = r.width() / total.max(loops.len()) as f32;
    for (i, (l, v)) in loops.iter().zip(&pct).enumerate() {
        let gap = (w * 0.14).min(4.0);
        let bar = egui::Rect::from_min_max(pos2(r.left() + i as f32 * w + gap, y(*v) + 5.0), pos2(r.left() + (i + 1) as f32 * w - gap, r.bottom()));
        let color = if !l["error"].is_null() { P.bad } else if *v < STABLE { P.warn } else { tint };
        // a line at the height that counts, over a body that fades
        let mut body = egui::Mesh::default();
        for (at, light) in [(bar.left_top(), 0.42), (bar.right_top(), 0.42), (bar.right_bottom(), 0.06), (bar.left_bottom(), 0.06)] {
            body.colored_vertex(at, color.gamma_multiply(light));
        }
        body.add_triangle(0, 1, 2);
        body.add_triangle(0, 2, 3);
        p.add(egui::Shape::mesh(body));
        p.rect_filled(bar.with_max_y(bar.top() + 3.0), 1, color);
    }
    // below this line the card did not hold
    p.extend(egui::Shape::dashed_line(&[pos2(r.left(), y(STABLE) + 5.0), pos2(r.right(), y(STABLE) + 5.0)], Stroke::new(1.0, P.soft), 5.0, 4.0));
    let worst = pct.iter().copied().fold(100.0, f64::min);
    let text = format!("{}: {} · {} {} %", t.t("stress.chart"), loops.len(), t.tx("pior", "worst"), t.num(worst, 1));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, text.clone()));
    if let Some(h) = resp.hover_pos() {
        let i = (((h.x - r.left()) / w) as usize).min(loops.len() - 1);
        let l = &loops[i];
        resp.on_hover_text(format!("{} · {} FPS · {} · {}", test_name(t, l["test"].as_str().unwrap_or("")), n(t, &l["fps"], 1, ""), n(t, &l["clock"], 0, " MHz"), n(t, &l["tempMax"], 0, " °C")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frames_and_score() {
        let b = base64::engine::general_purpose::STANDARD.encode([10_000u32, 10_000, 20_000, 0].iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>());
        let s = frame_stats(&frame_us(&b));
        assert_eq!((s["frames"].as_u64(), s["fps"].as_f64(), s["low1"].as_f64()), (Some(3), Some(75.0), Some(50.0)));
        assert_eq!(score(100.0, Some(25.0)), json!({ "raster": 1000.0, "rt": 250.0, "total": 500.0 }));
        assert!(score(100.0, None)["total"].is_null());
        assert!(software(&json!({ "vendorId": 5140 })) && !software(&json!({ "vendorId": 4318 })) && !software(&json!({})));
        assert_eq!(frame_us("not base64!").len(), 0);
        let d = json!({"ok":true,"settings":{"vsync":{"state":"set","value":1,"default":0},"aniso":{"state":"set","value":0,"default":0},"x":{"state":"unset"}}});
        assert_eq!(driver_flags(&d), ["driver_vsync"]);
        assert_eq!(driver_flags(&Value::Null), ["driver_unaudited"]);
    }
    #[test]
    fn results_stand_next_to_the_best_of_their_kind() {
        let r = |raster: f64, rt| json!({ "score": score(raster, rt) });
        let l = [r(100.0, Some(25.0)), r(400.0, None), r(100.0, Some(100.0)), r(300.0, None)];
        assert_eq!(shares(&l), [0.5, 1.0, 1.0, 0.75]); // without ray tracing there is no total, however many the points
        assert_eq!(points(&l[1]), (4000.0, true));
        assert_eq!(shares(&[json!({})]), [0.0]);
        // nor the points of another scene, or of a test that ended before the card was hot
        let with = |raster: f64, k: &str, v: Value| { let mut r = r(raster, Some(raster)); r[k] = v; r };
        let l = [with(100.0, "quick", json!(false)), with(200.0, "quick", json!(true)), with(400.0, "sceneVersion", json!(2)), with(50.0, "sceneVersion", json!(1))];
        assert_eq!(shares(&l), [1.0, 1.0, 1.0, 0.5]);
    }
    /// Both tabs, still and running, as pictures to look at.
    #[test]
    fn pictures() {
        use crate::raster::shots;
        let card = Gpu { name: "NVIDIA GeForce RTX 5060 Laptop GPU".into(), temp: Some(67.0), clock: Some(2805.0), power: Some(138.0), vram_total: Some(8 << 30), ..Default::default() };
        let sensors = Sensors::still(Snapshot { ready: true, gpus: vec![card], ..Default::default() }, Default::default());
        let info = json!({ "name": "NVIDIA GeForce RTX 5060 Laptop GPU", "driver": "32.0.15.7680" });
        let one = |i: i64, raster: f64, rt: Option<f64>, quick: bool, label: &str| {
            let s = |fps: f64| json!({ "frames": 900, "fps": fps, "avgMs": 1000.0 / fps, "low1": fps * 0.8 });
            json!({ "id": format!("g{i}"), "at": 1_766_000_000_000i64 - i * 90_000_000, "label": label, "quick": quick, "sceneVersion": 1 + i / 4, "score": score(raster, rt), "stats": { "raster": s(raster), "rt": rt.map(s) }, "gpu": info, "sensors": { "gpuClockAvg": 2790.0, "gpuPowerAvg": 141.0, "gpuTempMax": 71.0 }, "driver": ["driver_vsync"] })
        };
        let results = vec![one(0, 212.4, Some(96.1), false, "Depois do driver novo, com o gabinete aberto e as janelas do quarto fechadas"), one(1, 208.0, Some(97.0), false, ""), one(2, 230.0, Some(99.0), true, ""), one(3, 190.0, None, false, "sem RT"), one(4, 300.0, Some(120.0), false, "")];
        let loops: Vec<Value> = (0..20).map(|i| json!({ "index": i, "test": if i % 2 == 0 { "raster" } else { "rt" }, "fps": 200.0 - f64::from(i % 7) * 1.5, "clock": 2800.0, "tempMax": 70.0 + f64::from(i) * 0.4, "power": 140.0, "error": (i == 13).then_some("image") })).collect();
        let stress = |i: i64, stop: Option<&str>| json!({ "id": format!("s{i}"), "at": 1_766_000_000_000i64, "minutes": 10, "gpu": info, "summary": verdict(&loops, stop, 20, 90.0), "loops": loops });
        for (name, tab, running) in [("bench", 0, false), ("stress", 1, false), ("bench-run", 0, true), ("stress-run", 1, true)] {
            shots::rooms(&format!("gpu-{name}"), "gpubench", |_| {
                let mut p = Page { tab, lists: Some([results.clone(), vec![stress(0, Some("sensor_lost")), stress(1, None)]]), ..Default::default() };
                p.newest();
                if running {
                    p.hot = tab == 1;
                    let live = Live { phase: "run", test: "raster", at: 7, of: 20, fps: Some(187.0), now: Sample { clock: Some(2805.0), temp: Some(67.0), load: Some(99.0), power: Some(141.0) }, loops: loops[..6].to_vec() };
                    p.link = Some(Link { live: Arc::new(Mutex::new(live)), stop: Arc::default(), ctx: egui::Context::default() });
                    // one that takes longer than the picture
                    p.work.start(&egui::Context::default(), || {
                        std::thread::sleep(Duration::from_secs(20));
                        Ok(Value::Null)
                    });
                }
                p
            }, |p, ui, t| dh_core::Page::show(p, ui, &mut Cx { t, sensors: &sensors, go: &mut None }));
        }
    }
    /// The limit of the stress test: the card of the test, and what happens when it stops answering.
    #[test]
    fn the_limit_does_not_fail_in_silence() {
        let g = |n: &str, t| Gpu { name: n.into(), temp: Some(t), vram_total: Some(8 << 30), ..Default::default() };
        let two = Snapshot { gpus: vec![g("GeForce RTX 5060", 60.0), g("AMD Radeon(TM) Graphics", 40.0)], ..Default::default() };
        let temp = |s: &Snapshot, a: &str| card(s, a).and_then(|g| g.temp);
        assert_eq!([temp(&two, "NVIDIA GeForce RTX 5060"), temp(&two, "AMD Radeon(TM) Graphics"), temp(&two, "Intel Arc")], [Some(60.0), Some(40.0), None]);
        assert_eq!(temp(&Snapshot { gpus: vec![g("RTX", 50.0)], ..Default::default() }, "Something else"), Some(50.0), "the only one there is");
        let ago = |s| Some(Duration::from_secs(s));
        assert_eq!([too_much(Some(90.0), Some(90.0), ago(0)), too_much(Some(89.0), Some(90.0), ago(0)), too_much(Some(200.0), None, ago(0))], [Some(End::Hot), None, None]);
        assert_eq!([too_much(None, Some(90.0), ago(3)), too_much(None, Some(90.0), ago(BLIND)), too_much(None, Some(90.0), None), too_much(None, None, ago(99))], [None, Some(End::Blind), None, None]);
        let v = verdict(&[l(100.0, Some(2000.0), None)], Some("sensor_lost"), 9, 95.0);
        assert_eq!((v["verdict"].as_str(), v["stop"].as_str()), (Some("cancelled"), Some("sensor_lost")));
    }
    #[test]
    fn a_result_not_shown_yet_is_kept_on_closing() {
        let mut p = Page { lists: Some(Default::default()), ..Default::default() };
        assert!(dh_core::Page::close(&mut p).is_none());
        p.work.start(&egui::Context::default(), || Ok(json!({})));
        // the answer comes from another thread; `close` asks once
        std::thread::sleep(Duration::from_millis(300));
        assert!(dh_core::Page::close(&mut p).is_some()); // not run: it writes the real history
    }
    /// As a person goes: a name is typed, a stress test runs first, then the benchmark; a cancelled one says nothing; one
    /// result is erased.
    #[test]
    fn a_stress_test_and_a_benchmark_one_after_the_other() {
        use egui_kittest::kittest::Queryable;
        let mut h = crate::testing::harness(Page { lists: Some(Default::default()), label: "driver novo".into(), ..Default::default() });
        h.step();
        let run = |h: &mut egui_kittest::Harness<'_, Page>, hot: bool, stop: bool, r: Res<Value>| {
            let ctx = h.ctx.clone();
            let p = h.state_mut();
            p.hot = hot;
            p.link = Some(Link { live: Arc::default(), stop: Arc::new(stop.into()), ctx: ctx.clone() });
            p.work.start(&ctx, move || r);
            for _ in 0..200 {
                h.step();
                if !h.state().work.running() && !h.state().written.running() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            h.step();
        };
        let loops = vec![l(100.0, Some(2000.0), None)];
        run(&mut h, true, false, Ok(json!({ "id": "s1", "at": 1, "minutes": 5, "summary": verdict(&loops, None, 1, 95.0), "loops": loops })));
        assert_eq!((h.state().label.as_str(), h.state().lists.as_ref().unwrap()[1].len()), ("driver novo", 1));
        run(&mut h, false, true, Err(why(End::Cancelled)));
        assert!(h.state().label == "driver novo" && !format!("{:?}", h.state().say).contains("ancel"));
        for (id, fps) in [("g1", 100.0), ("g2", 120.0)] {
            run(&mut h, false, false, Ok(json!({ "id": id, "at": 2, "label": id, "score": score(fps, None), "stats": {}, "gpu": {} })));
        }
        assert!(h.state().label.is_empty() && h.state().open[0] == "g2" && h.state().lists.as_ref().unwrap()[0].len() == 2);
        // the newest is the first of the list; it asks before it erases
        h.get_all_by_label(h_delete()).next().unwrap().click_accesskit();
        (0..5).for_each(|_| h.step());
        assert_eq!(h.state().delete, Some((0, "g2".into())));
        assert_eq!(h.state().lists.as_ref().unwrap()[0].len(), 2);
        h.key_press(egui::Key::Escape);
        (0..5).for_each(|_| h.step());
        assert!(h.state().delete.is_none() && h.state().lists.as_ref().unwrap()[0].len() == 2);
    }
    fn h_delete() -> &'static str {
        static T: std::sync::LazyLock<I18n> = std::sync::LazyLock::new(|| I18n::new(dh_core::i18n::Lang::Pt));
        T.t("gpubench.delete")
    }
    fn l(fps: f64, clock: Option<f64>, error: Option<&str>) -> Value {
        json!({ "test": "raster", "fps": fps, "clock": clock, "tempMax": 70, "power": 200, "error": error })
    }
    #[test]
    fn verdicts() {
        let v = |loops: &[Value], stop, planned| verdict(loops, stop, planned, 95.0)["verdict"].as_str().unwrap().to_string();
        let good = [l(100.0, Some(2000.0), None), l(99.0, Some(1990.0), None)];
        assert_eq!(v(&good, None, 2), "pass");
        assert_eq!(v(&good, None, 5), "cancelled");
        assert_eq!(v(&good, Some("temp_limit"), 5), "stopped");
        assert_eq!(v(&good, Some("device_lost"), 5), "fail");
        assert_eq!(v(&[l(100.0, Some(2000.0), None), l(90.0, Some(1999.0), None)], None, 2), "inconclusive");
        let hot = verdict(&[l(100.0, Some(2000.0), None), l(90.0, Some(1800.0), None)], None, 2, 95.0);
        assert!(hot["verdict"] == "fail" && hot["throttled"] == true && hot["clockDrop"] == 10.0);
        assert_eq!(v(&[l(100.0, None, None), l(90.0, None, None)], None, 2), "fail"); // no clock: cannot be excused
        assert_eq!(verdict(&[l(100.0, None, Some("ids"))], None, 1, 95.0)["reasons"], json!(["errors"]));
        let cut = verdict(&[l(100.0, Some(2000.0), None), l(80.0, Some(1500.0), None)], Some("temp_limit"), 9, 95.0);
        assert_eq!((cut["verdict"].as_str(), &cut["reasons"]), (Some("stopped"), &json!([])));
        assert_eq!(plan(5, "alternate", true).len(), 10);
        assert_eq!(plan(5, "rt", false)[..2], ["raster", "raster"]);
        assert!(device_lost("present: 0x887A0005") && device_lost("Device was REMOVED") && !device_lost("dxr_unsupported"));
    }
    /// The shipped engine and the source it was built from agree on the scene. `--vectors` prints numbers: no window, no GPU work.
    #[test]
    fn shipped_engine_keeps_the_scene_contract() {
        let mut c = proc::hidden(fsx::shipped(&["DarkHub.GpuBench.exe"]).unwrap());
        c.arg("--vectors");
        let out: Value = serde_json::from_str(proc::output(c, Duration::from_secs(20)).unwrap().trim()).unwrap();
        let ours: Value = serde_json::from_str(&gpubench_core::vectors().to_string()).unwrap();
        assert_eq!(out, ours);
    }
    #[test]
    fn a_proof_path_leads_to_the_root() {
        use gpubench_core::proof::*;
        let leaves: Vec<_> = (0..5u8).map(|i| frame_root(&[i; 4])).collect();
        assert_ne!(merkle_root(&leaves), merkle_root(&leaves[..4]));
        assert!(merkle_path(&leaves, 3).len() >= 2 && hex(&leaves[0]).len() == 64);
    }
}
