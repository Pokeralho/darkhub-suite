//! Errors, NDJSON progress and cancellation shared by every command.
use serde_json::{json, Value};
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub struct Fail {
    pub code: &'static str,
    pub msg: String,
    /// Where the overwritten sectors were saved, when the failure came after that.
    pub backup: Option<String>,
}

impl Fail {
    pub fn new(code: &'static str, msg: impl Into<String>) -> Self {
        Self { code, msg: msg.into(), backup: None }
    }
}

/// The device is no longer there, as opposed to a sector that cannot be read.
pub fn is_gone(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(21 | 55 | 433 | 1006 | 1110 | 1112 | 1167 | 1617))
}

impl From<io::Error> for Fail {
    fn from(e: io::Error) -> Self {
        let code = match e.raw_os_error() {
            Some(5) => "access_denied",
            Some(32) | Some(33) => "in_use",
            Some(2) | Some(3) => "not_found",
            Some(21) => "not_ready",
            _ if is_gone(&e) => "device_gone",
            Some(23) | Some(1117) => "io_error",
            // also a file over 4 GB on FAT32 (223), which Windows may tell in the same way as a full drive
            Some(39) | Some(112) | Some(223) => "disk_full",
            _ => match e.kind() {
                io::ErrorKind::NotFound => "not_found",
                io::ErrorKind::PermissionDenied => "access_denied",
                io::ErrorKind::ResourceBusy => "in_use",
                _ => "io_error",
            },
        };
        let hint = if code == "access_denied" { " Execute como Administrador." } else { "" };
        Fail::new(code, format!("{e}.{hint}"))
    }
}

pub type R<T> = Result<T, Fail>;

static CANCEL: AtomicBool = AtomicBool::new(false);

pub fn cancelled() -> bool {
    CANCEL.load(Ordering::Relaxed)
}

/// Stops the long command that is running; the next one starts clean.
pub fn request_cancel() {
    CANCEL.store(true, Ordering::Relaxed);
}

pub fn reset_cancel() {
    CANCEL.store(false, Ordering::Relaxed);
}

/// Where progress events go.
pub type Sink = Arc<dyn Fn(&Value) + Send + Sync>;

pub fn emit(v: &Value) {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

/// Throttled progress reporter with speed / ETA.
pub struct Progress {
    started: Instant,
    last: Option<Instant>,
    every: Duration,
    pub quiet: bool,
    sink: Sink,
}

impl Progress {
    pub fn to(sink: Sink) -> Self {
        Self { started: Instant::now(), last: None, every: Duration::from_millis(250), quiet: false, sink }
    }
    pub fn silent() -> Self {
        Self { quiet: true, ..Self::to(Arc::new(|_| {})) }
    }
    pub fn elapsed(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }
    pub fn tick(&mut self, phase: &str, done: u64, total: u64, extra: Value) {
        if self.quiet {
            return;
        }
        let now = Instant::now();
        if done < total && self.last.is_some_and(|l| now - l < self.every) {
            return;
        }
        self.last = Some(now);
        let secs = self.elapsed().max(0.001);
        let speed = done as f64 / secs;
        let eta = if speed > 0.0 && total > done { ((total - done) as f64 / speed).round() as u64 } else { 0 };
        let mut v = json!({
            "event": "progress", "phase": phase, "bytes": done, "total": total,
            "percent": if total > 0 { (done as f64 * 1000.0 / total as f64).round() / 10.0 } else { 0.0 },
            "speed_bps": speed.round() as u64, "eta_s": eta,
        });
        if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
            for (k, x) in e {
                o.insert(k.clone(), x.clone());
            }
        }
        (self.sink)(&v);
    }
    pub fn event(&self, v: Value) {
        if !self.quiet {
            (self.sink)(&v);
        }
    }
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn unhex(s: &str) -> R<Vec<u8>> {
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    if s.len() % 2 != 0 {
        return Err(Fail::new("bad_args", "hex com número ímpar de dígitos"));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| Fail::new("bad_args", "hex inválido")))
        .collect()
}
