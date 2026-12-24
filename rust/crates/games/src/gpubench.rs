//! GPU benchmark and stress test. The shipped engine renders in its own window and answers over JSON lines; the scene,
//! the proof contract and the score formula are the ones of docs/GPU_BENCHMARK.md.
use crate::fsx::{self, Res, fail};
use crate::say::{Say, fill, settle};
use base64::Engine as _;
use dh_core::i18n::I18n;
use dh_core::sensors::Sensors;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, proc, settings};
use eframe::egui::{self, RichText, Sense, Stroke, Ui, pos2, vec2};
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
        Ok(Self { _group: proc::Group::new(&child), child, input, lines, link, sensors, adapter: String::new(), samples: vec![], next: Instant::now(), limit })
    }
    fn sample(&mut self) -> Option<End> {
        if Instant::now() < self.next {
            return None;
        }
        self.next = Instant::now() + Duration::from_secs(1);
        let s = self.sensors.snapshot();
        let g = s.gpus.iter().find(|g| !self.adapter.is_empty() && g.name == self.adapter).or(s.main_gpu())?;
        let x = Sample { clock: g.clock, temp: g.temp, load: g.load, power: g.power };
        self.samples.push(x);
        self.link.set(|l| l.now = x);
        (self.limit.is_some() && x.temp >= self.limit).then_some(End::Hot)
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
        End::Cancelled | End::Hot => fail("Cancelado.", "Cancelled."),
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
    let driver = e.ask(json!({ "cmd": "driver" })).unwrap_or_default();
    let raster = frame_stats(&us[0]);
    let mut stats = json!({ "raster": raster });
    let rt = (tests.len() > 1).then(|| frame_stats(&us[1]));
    if let Some(r) = &rt {
        stats["rt"] = r.clone();
    }
    let f = |v: &Value| v["fps"].as_f64().unwrap_or(0.0);
    if f(&raster) == 0.0 {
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
    delete: Option<(usize, String)>,
    say: Say,
}
impl Default for Page {
    fn default() -> Self {
        Self { tab: 0, lists: None, load: Job::default(), label: String::new(), quick: false, minutes: 10, kind: "alternate", limit: 95.0, work: Job::default(), hot: false, link: None, delete: None, say: Say::default() }
    }
}

impl dh_core::Page for Page {
    fn open_tab(&mut self, id: &str) {
        self.tab = (id == "stress") as u8;
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        ui::title(ui, t.t("nav.gpubench"), t.t("gpubench.subtitle"));
        if self.lists.is_none() && !self.load.running() {
            self.load.start(ui.ctx(), || [stored("gpubench"), stored("gpubench-stress")]);
        }
        if let Some(r) = self.load.poll() {
            self.lists = Some(r.unwrap_or_default());
        }
        if let Some(r) = self.work.poll() {
            match settle(r) {
                Ok(v) => {
                    let k = self.hot as usize;
                    let l = &mut self.lists.get_or_insert_default()[k];
                    l.insert(0, v);
                    l.truncate([50, 20][k]);
                    self.save(t, k);
                }
                Err(e) => self.say.bad(t, &e),
            }
            self.link = None;
        }
        let busy = self.work.running();
        ui.add_enabled_ui(!busy, |ui| ui::tabs(ui, &mut self.tab, &[(0, "Benchmark"), (1, t.t("stress.title"))]));
        self.say.show(ui);
        if busy {
            self.running(ui, t);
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
                    self.save(t, k);
                }
            }
        }
    }
}

fn n(t: &I18n, v: &Value, digits: usize, unit: &str) -> String {
    v.as_f64().map_or("--".into(), |x| format!("{}{unit}", t.num(x, digits)))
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

impl Page {
    fn save(&mut self, t: &I18n, k: usize) {
        let Some(l) = &self.lists else { return };
        if let Err(e) = settings::save(["gpubench", "gpubench-stress"][k], &l[k]) {
            self.say.bad(t, &e.into());
        }
    }
    fn begin(&mut self, ui: &Ui, cx: &Cx, hot: bool) {
        self.say.clear();
        self.hot = hot;
        let link = Link { live: Arc::default(), stop: Arc::default(), ctx: ui.ctx().clone() };
        self.link = Some(link.clone());
        let (s, quick, label, m, k, lim) = (cx.sensors.clone(), self.quick, self.label.trim().to_string(), self.minutes, self.kind, self.limit);
        self.work.start(ui.ctx(), move || if hot { stress(link, s, m, k, lim) } else { bench(link, s, quick, label) });
    }
    fn running(&mut self, ui: &mut Ui, t: &I18n) {
        let Some(k) = &self.link else { return };
        let l = k.live.lock().unwrap_or_else(|e| e.into_inner()).clone();
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                dh_core::ui::spinner(ui);
                ui.label(match (l.phase, self.hot) {
                    ("", _) => t.t("gpubench.preparing").to_string(),
                    ("warm", true) => t.t("stress.warming").to_string(),
                    ("warm", false) => format!("{}: {}", t.t("gpubench.phase.warm"), test_name(t, l.test)),
                    (_, true) => format!("{} · {}", fill(t.t("stress.loop"), &[("a", &l.at.to_string()), ("b", &l.of.to_string())]), test_name(t, l.test)),
                    _ => format!("{} {}/{}", test_name(t, l.test), l.at, l.of),
                });
                if ui::danger(ui, t.t(if self.hot { "stress.stop" } else { "gpubench.cancel" }), !k.stop.load(Relaxed)).clicked() {
                    k.stop.store(true, Relaxed);
                }
            });
            let v = |x: Option<f32>, u: &str| x.map_or("--".into(), |x| format!("{} {u}", t.num(x as f64, 0)));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 34.0;
                ui::stat(ui, "FPS", &l.fps.map_or("--".into(), |f| t.num(f, 0)), P.strong);
                ui::stat(ui, "°C", &v(l.now.temp, "°C"), if self.hot && l.now.temp.is_some_and(|x| x >= self.limit - 5.0) { P.bad } else { P.strong });
                ui::stat(ui, "MHz", &v(l.now.clock, "MHz"), P.strong);
                ui::stat(ui, "W", &v(l.now.power, "W"), P.strong);
            });
            ui::help(ui, t.tx("O teste aparece em uma janela própria. Fechar aquela janela cancela.", "The test shows in its own window. Closing that window cancels it."));
            if self.hot {
                chart(ui, t, &l.loops, l.of);
            }
        });
    }
    fn bench(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.label).hint_text(t.t("bench.labelPh")).char_limit(80).desired_width(260.0));
                dh_core::ui::check(ui, &mut self.quick, t.t("gpubench.quick"));
            });
            if ui::primary(ui, t.t("gpubench.runLocal"), self.lists.is_some()).clicked() {
                self.begin(ui, cx, false);
            }
            ui::help(ui, t.tx("Feche jogos e navegadores antes: tudo que usa a placa de vídeo reduz a pontuação.", "Close games and browsers first: anything using the graphics card lowers the score."));
        });
        ui::notice(ui, P.muted, t.tx("O ranking online ainda não está no ar: o servidor dele não foi publicado. O teste local funciona inteiro sem ele, e nada é enviado.", "The online ranking is not up yet: its server has not been published. The local test works fully without it, and nothing is sent."));
        let Some(l) = self.lists.as_ref().map(|l| l[0].clone()) else { return };
        if let Some(r) = l.first() {
            ui::card(ui, |ui| {
                ui::section(ui, t.t("gpubench.latest"));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 34.0;
                    let whole = !r["score"]["total"].is_null();
                    if whole {
                        ui::stat(ui, t.t("gpubench.total"), &n(t, &r["score"]["total"], 0, ""), P.corona);
                    }
                    ui::stat(ui, t.t("gpubench.raster"), &n(t, &r["score"]["raster"], 0, ""), if whole { P.strong } else { P.corona });
                    ui::stat(ui, t.t("gpubench.rt"), &n(t, &r["score"]["rt"], 0, ""), P.strong);
                });
                if r["score"]["total"].is_null() {
                    ui::help(ui, t.tx("Esta placa não faz ray tracing, então a pontuação é só a de rasterização.", "This card does not do ray tracing, so the score is the rasterization one only."));
                }
                details(ui, t, r);
            });
        }
        ui::section(ui, t.t("gpubench.history"));
        if l.is_empty() {
            ui::help(ui, t.t("gpubench.empty"));
        }
        for r in &l {
            ui.push_id(r["id"].as_str(), |ui| {
                let s = &r["score"];
                let points = if s["total"].is_null() { &s["raster"] } else { &s["total"] };
                let only = if s["total"].is_null() { format!(" ({})", t.t("gpubench.raster")) } else { String::new() };
                let mut head = format!("{}{only} · {} · {}", n(t, points, 0, ""), r["gpu"]["name"].as_str().unwrap_or("--"), fsx::when(t, r["at"].as_i64().unwrap_or(0)));
                if let Some(x) = r["label"].as_str().filter(|x| !x.is_empty()) {
                    head = format!("{x} · {head}");
                }
                if r["quick"] == true {
                    head += &format!(" · {}", t.t("bench.quickShort"));
                }
                dh_core::ui::fold(head).show(ui, |ui| {
                    details(ui, t, r);
                    if ui::danger(ui, t.t("gpubench.delete"), true).clicked() {
                        self.delete = Some((0, r["id"].as_str().unwrap_or("").into()));
                    }
                });
            });
        }
    }
    fn stress(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        ui::card(ui, |ui| {
            ui::help(ui, t.t("stress.help"));
            ui.horizontal(|ui| {
                ui.label(t.t("stress.duration"));
                for m in [5, 10, 20, 60] {
                    dh_core::ui::choice(ui, &mut self.minutes, m, fill(t.t("stress.minutes"), &[("n", &m.to_string())]));
                }
            });
            ui.horizontal(|ui| {
                ui.label(t.t("stress.load"));
                for (k, l) in [("alternate", "stress.load.alternate"), ("raster", "stress.load.raster"), ("rt", "stress.load.rt")] {
                    dh_core::ui::choice(ui, &mut self.kind, k, t.t(l));
                }
            });
            ui.horizontal(|ui| {
                ui.label(t.t("stress.limit"));
                for d in [80.0, 85.0, 90.0, 95.0] {
                    dh_core::ui::choice(ui, &mut self.limit, d, format!("{d} °C"));
                }
            });
            if cx.sensors.snapshot().main_gpu().is_some_and(|g| g.temp.is_none()) {
                ui::notice(ui, P.warn, t.t("stress.noTemp"));
            }
            ui::notice(ui, P.warn, t.t("stress.warn"));
            if ui::primary(ui, t.t("stress.start"), self.lists.is_some()).clicked() {
                self.begin(ui, cx, true);
            }
        });
        let Some(l) = self.lists.as_ref().map(|l| l[1].clone()) else { return };
        for (i, r) in l.iter().enumerate() {
            if i == 1 {
                ui::section(ui, t.t("stress.history"));
            }
            let s = &r["summary"];
            let v = s["verdict"].as_str().unwrap_or("cancelled");
            let color = match v {
                "pass" => P.ok,
                "fail" => P.bad,
                "inconclusive" | "stopped" => P.warn,
                _ => P.muted,
            };
            ui.push_id(r["id"].as_str(), |ui| {
                ui::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(t.t(&format!("stress.verdict.{v}"))).font(theme::semibold(15.0)).color(color));
                        ui.label(RichText::new(format!("{} · {} · {}", r["gpu"]["name"].as_str().unwrap_or("--"), fill(t.t("stress.minutes"), &[("n", &r["minutes"].to_string())]), fsx::when(t, r["at"].as_i64().unwrap_or(0)))).color(P.muted));
                        if ui::danger(ui, t.t("gpubench.delete"), true).clicked() {
                            self.delete = Some((1, r["id"].as_str().unwrap_or("").into()));
                        }
                    });
                    for w in s["reasons"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                        ui.label(fill(t.t(&format!("stress.reason.{w}")), &[("n", &s["errors"].to_string())]));
                    }
                    if v == "inconclusive" {
                        ui.label(t.t("stress.inconclusive"));
                    }
                    if s["throttled"] == true {
                        ui.label(fill(t.t("stress.throttled"), &[("n", &n(t, &s["clockDrop"], 1, ""))]));
                    }
                    if s["noTempSensor"] == true {
                        ui::notice(ui, P.warn, t.t("stress.noTemp"));
                    }
                    ui::facts(ui, "stress", &[(t.t("stress.stability").into(), n(t, &s["stability"], 1, " %")), (t.t("stress.errors").into(), n(t, &s["errors"], 0, "")), (t.t("stress.tempMax").into(), n(t, &s["tempMax"], 0, " °C")), (t.t("stress.clockDrop").into(), n(t, &s["clockDrop"], 1, " %"))]);
                    if i == 0 {
                        let loops = r["loops"].as_array().cloned().unwrap_or_default();
                        chart(ui, t, &loops, loops.len());
                    }
                });
            });
        }
    }
}

fn details(ui: &mut Ui, t: &I18n, r: &Value) {
    let mut v = vec![(t.t("dlss5.gpu").to_string(), format!("{} · driver {}", r["gpu"]["name"].as_str().unwrap_or("--"), r["gpu"]["driver"].as_str().unwrap_or("--")))];
    for k in ["raster", "rt"] {
        let s = &r["stats"][k];
        v.push((test_name(t, k).into(), if s.is_object() { format!("{} FPS · 1% low {} · {} ms", n(t, &s["fps"], 1, ""), n(t, &s["low1"], 1, ""), n(t, &s["avgMs"], 2, "")) } else { t.t("gpubench.noDxr").into() }));
    }
    let s = &r["sensors"];
    v.push((t.tx("Média da placa", "Card average").into(), format!("{} · {} · {} ({} {})", n(t, &s["gpuClockAvg"], 0, " MHz"), n(t, &s["gpuPowerAvg"], 0, " W"), n(t, &s["gpuTempAvg"], 0, " °C"), t.t("gpubench.max"), n(t, &s["gpuTempMax"], 0, " °C"))));
    ui::facts(ui, "gpu-details", &v);
    if let Some(d) = driver_text(t, &r["driver"]) {
        ui::help(ui, &d);
    }
}

/// Each loop as a share of the best loop of its test; a loop with a wrong frame is marked.
fn chart(ui: &mut Ui, t: &I18n, loops: &[Value], total: usize) {
    if loops.is_empty() {
        return;
    }
    ui::help(ui, t.t("stress.chart"));
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 120.0), Sense::hover());
    let best = |test: &Value| loops.iter().filter(|l| l["test"] == *test).filter_map(|l| l["fps"].as_f64()).fold(0.0, f64::max);
    let pct: Vec<f64> = loops.iter().map(|l| if best(&l["test"]) > 0.0 { l["fps"].as_f64().unwrap_or(0.0) / best(&l["test"]) * 100.0 } else { 0.0 }).collect();
    let low = pct.iter().copied().fold(90.0, f64::min).floor();
    let y = |p: f64| r.bottom() - ((p - low) / (100.0 - low).max(1.0)) as f32 * r.height();
    let p = ui.painter();
    p.rect_filled(r, 6.0, P.bg);
    p.hline(r.x_range(), y(STABLE), Stroke::new(1.0, P.warn.gamma_multiply(0.6)));
    let w = r.width() / total.max(loops.len()) as f32;
    for (i, (l, v)) in loops.iter().zip(&pct).enumerate() {
        let bar = egui::Rect::from_min_max(pos2(r.left() + i as f32 * w + 0.5, y(*v)), pos2(r.left() + (i + 1) as f32 * w - 0.5, r.bottom()));
        p.rect_filled(bar, 1.0, if !l["error"].is_null() { P.bad } else if *v < STABLE { P.warn } else { P.ok.gamma_multiply(0.75) });
    }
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
