//! DarkHub Cleaner Core: native engine behind the "Limpeza profunda" page.
//!
//! Every command prints one JSON object (`{"ok":true,...}` / `{"ok":false,"code":..,"error":..}`).
//! Anything that deletes is a simulation unless `--apply` is passed.
//!
//!   targets   [--winapp2 F]                          cleanable targets (built-in + winapp2) found on this PC
//!   scan      --ids-file F [--winapp2 F]             what each chosen target would delete (files, bytes, sample)
//!   clean     --ids-file F [--winapp2 F] [--apply] [--shred N] [--before MS] [--bin-before MS]
//!             MS: the `at` of the analysis. Newer files stay; the Recycle Bin, which may have its own, is left alone when it got more
//!   browsers  [--browser chrome,edge,firefox] [--apply]   VACUUM of the browsers' SQLite databases
//!   reg-scan                                         missing shared DLLs, orphan App Paths, dead Run/Startup entries
//!   reg-clean --ids-file F --backup F.reg [--apply]  removes chosen findings after writing the .reg backup
//!   recycle-bin [--apply]                            size of the Recycle Bin (all drives); --apply empties it
//!
//! The Recycle Bin is also the built-in target `dh:recycle-bin` of scan/clean.
//!
//! Test-only options keep everything inside throwaway places: `--test-root DIR` (files and browsers; the Recycle
//! Bin is left out entirely), `--root HKCU\Software\DarkHubCleanerTest...` and `--startup-folder DIR` (registry).
mod browsers;
mod files;
#[cfg(windows)]
mod recycle;
#[cfg(windows)]
mod registry;
mod safety;
pub mod util;
mod winapp2;
#[cfg(test)]
mod tests;

pub use files::Watch;
use safety::Env;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, SystemTime};
use util::{Fail, R};

struct Args {
    cmd: String,
    opts: HashMap<String, String>,
}

impl Args {
    fn parse(argv: &[String]) -> Args {
        let mut opts = HashMap::new();
        let mut cmd = String::new();
        let mut i = 0;
        while i < argv.len() {
            let a = &argv[i];
            if let Some(k) = a.strip_prefix("--") {
                if i + 1 < argv.len() && !argv[i + 1].starts_with("--") {
                    opts.insert(k.to_string(), argv[i + 1].clone());
                    i += 1;
                } else {
                    opts.insert(k.to_string(), "true".into());
                }
            } else if cmd.is_empty() {
                cmd = a.clone();
            }
            i += 1;
        }
        Args { cmd, opts }
    }
    fn get(&self, k: &str) -> Option<&str> {
        self.opts.get(k).map(|s| s.as_str())
    }
    fn flag(&self, k: &str) -> bool {
        self.get(k).is_some_and(|v| v != "false")
    }
}

fn env_of(a: &Args) -> Env {
    match a.get("test-root") {
        Some(d) => Env::rooted(Path::new(d)),
        None => Env::from_process(),
    }
}

/// winapp2.ini is read as text with a size cap; invalid UTF-8 is replaced, never executed.
fn read_winapp2(a: &Args) -> R<Option<String>> {
    let Some(f) = a.get("winapp2") else { return Ok(None) };
    let md = std::fs::metadata(f)?;
    if md.len() > 16 << 20 {
        return Err(Fail::new("too_big", "winapp2.ini maior que 16 MB"));
    }
    Ok(Some(String::from_utf8_lossy(&std::fs::read(f)?).into_owned()))
}

fn read_ids(a: &Args) -> R<Vec<String>> {
    // who has the engine inside gives them here: a file would stay behind when it is closed in the middle
    let list = match a.get("ids") {
        Some(l) => l.as_bytes().to_vec(),
        None => std::fs::read(a.get("ids-file").ok_or_else(|| Fail::new("bad_args", "falta --ids-file"))?)?,
    };
    let v: Value = serde_json::from_slice(&list).map_err(|e| Fail::new("bad_args", format!("ids-file inválido: {e}")))?;
    Ok(v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default())
}

fn reg_exists(full: &str) -> bool {
    #[cfg(windows)]
    return registry::exists(full);
    #[cfg(not(windows))]
    {
        let _ = full;
        false
    }
}

#[cfg(windows)]
fn reg_sources(a: &Args) -> R<registry::Sources> {
    match a.get("root") {
        Some(r) => registry::Sources::test(r, a.get("startup-folder").map(PathBuf::from).unwrap_or_default()),
        None => Ok(registry::Sources::system()),
    }
}

const RECYCLE_ID: &str = "dh:recycle-bin";

/// The Recycle Bin as a built-in target of the page. It has no folder rules: the Shell API measures and empties it.
fn recycle_target() -> Value {
    json!({
        "id": RECYCLE_ID, "name": "Lixeira", "category": "Windows", "source": "builtin", "special": "recycle_bin",
        "warning": "Esvaziar a Lixeira é definitivo: os itens não podem mais ser restaurados.",
        "rules": [], "rejected": [], "ignored_registry": 0,
    })
}

/// Measures the Recycle Bin and, with `apply`, empties it and measures again (what was freed is what left it). Windows only empties
/// all of it, so nothing goes when something came in after `at`: the person did not see it in the analysis.
fn recycle_run(apply: bool, at: SystemTime) -> R<Value> {
    #[cfg(windows)]
    {
        let (shell_bytes, shell_items) = recycle::query()?;
        // $R entries that lost their $I record: invisible to the Shell, so measured and removed here
        let bins = recycle::user_bin_dirs();
        if apply && bins.iter().any(|d| recycle::newer_in(d, at)) {
            return Err(Fail::new("changed", "a Lixeira recebeu itens depois da análise, e nada saiu dela: confira o novo tamanho e apague de novo"));
        }
        let orphans: Vec<recycle::Orphan> = bins.iter().flat_map(|d| recycle::orphans_in(d)).collect();
        let orphan_bytes: u64 = orphans.iter().map(|o| o.bytes).sum();
        let bytes = shell_bytes + orphan_bytes;
        let items = shell_items + orphans.len() as u64;
        let (mut freed_bytes, mut freed_items, mut left) = (bytes, items, (0u64, 0u64));
        // shown by the page as "examples of what will be deleted" (plain paths, like the file targets)
        let mut sample: Vec<String> = orphans.iter().take(20).map(|o| format!("{} (item órfão da Lixeira, sem registro)", o.path.to_string_lossy())).collect();
        if apply && items > 0 {
            if shell_items > 0 {
                recycle::empty()?;
            }
            // emptying can itself leave new orphans (a file in use): look again after it
            let after: Vec<recycle::Orphan> = bins.iter().flat_map(|d| recycle::orphans_in(d)).collect();
            let mut stuck = (0u64, 0u64);
            sample.clear();
            for o in &after {
                if !recycle::remove_orphan(o) {
                    let rest = recycle::orphans_in(o.path.parent().unwrap_or(&o.path)).into_iter().find(|x| x.path == o.path).map(|x| x.bytes).unwrap_or(0);
                    stuck = (stuck.0 + rest, stuck.1 + 1);
                    sample.push(format!("{} (em uso, não apagado)", o.path.to_string_lossy()));
                }
            }
            let shell_left = recycle::query()?;
            left = (shell_left.0 + stuck.0, shell_left.1 + stuck.1);
            freed_bytes = bytes.saturating_sub(left.0);
            freed_items = items.saturating_sub(left.1);
        }
        Ok(json!({
            "id": RECYCLE_ID, "name": "Lixeira", "files": freed_items, "bytes": freed_bytes, "locked": left.1, "denied": 0,
            "protected": 0, "links": 0, "sample": sample, "refused": [], "before": { "bytes": bytes, "items": items },
            "orphans": { "items": orphans.len(), "bytes": orphan_bytes },
        }))
    }
    #[cfg(not(windows))]
    {
        let _ = (apply, at);
        Err(Fail::new("unsupported", "Lixeira só no Windows"))
    }
}

fn run(a: &Args, watch: &Watch) -> R<Value> {
    match a.cmd.as_str() {
        "targets" => {
            let env = env_of(a);
            let text = read_winapp2(a)?;
            let (targets, stats) = winapp2::load_all(&env, text.as_deref(), &reg_exists);
            let mut list: Vec<Value> = targets.iter().map(|t| t.to_json()).collect();
            if a.get("test-root").is_none() {
                list.insert(0, recycle_target());
            }
            Ok(json!({ "targets": list, "stats": stats }))
        }
        "scan" | "clean" => {
            let env = env_of(a);
            let ids = read_ids(a)?;
            let text = read_winapp2(a)?;
            let (targets, _) = winapp2::load_all(&env, text.as_deref(), &reg_exists);
            let chosen: Vec<&winapp2::Target> = targets.iter().filter(|t| ids.contains(&t.id)).collect();
            let apply = a.cmd == "clean" && a.flag("apply");
            let shred = a.get("shred").map(|v| v.parse::<u32>().map_err(|_| Fail::new("bad_args", "--shred precisa ser 1 a 7"))).transpose()?.unwrap_or(0);
            if shred > 7 {
                return Err(Fail::new("bad_args", "--shred precisa ser 1 a 7"));
            }
            let sample = a.get("sample").and_then(|v| v.parse().ok()).unwrap_or(30);
            let moment = |k: &str| a.get(k).map(|v| {
                // floored to the millisecond, so one more keeps what was there at that moment
                let ms = v.parse::<u64>().ok().filter(|n| *n < 1 << 48).ok_or_else(|| Fail::new("bad_args", format!("--{k} inválido")))?;
                R::Ok(SystemTime::UNIX_EPOCH + Duration::from_millis(ms + 1))
            }).transpose();
            let at = moment("before")?.unwrap_or_else(SystemTime::now);
            let bin_at = moment("bin-before")?.unwrap_or(at);
            let mut out = files::run(&env, &chosen, &files::Opts { apply, shred, sample, at, watch });
            let bin = a.get("test-root").is_none() && ids.iter().any(|i| i == RECYCLE_ID);
            if bin && !watch.cancel.load(Relaxed) {
                let r = match recycle_run(apply, bin_at) {
                    // the files are already gone (or counted): their numbers must reach the user
                    Err(e) if !chosen.is_empty() => json!({ "id": RECYCLE_ID, "name": "Lixeira", "files": 0, "bytes": 0, "locked": 0, "denied": 0, "protected": 0, "links": 0, "sample": [], "refused": [], "error": e.msg }),
                    r => r?,
                };
                for k in ["files", "bytes"] {
                    out["total"][k] = json!(out["total"][k].as_u64().unwrap_or(0) + r[k].as_u64().unwrap_or(0));
                }
                if let Some(t) = out["targets"].as_array_mut() {
                    t.insert(0, r);
                }
            }
            out["unknown_ids"] = json!(ids.iter().filter(|i| !(bin && *i == RECYCLE_ID) && !targets.iter().any(|t| &t.id == *i)).collect::<Vec<_>>());
            Ok(out)
        }
        "browsers" => {
            let env = env_of(a);
            let which: Vec<String> = a.get("browser").map(|s| s.split(',').map(|x| x.trim().to_lowercase()).collect()).unwrap_or_default();
            let root = a.get("test-root").map(PathBuf::from);
            Ok(browsers::vacuum(&env, &which, root.as_deref(), a.flag("apply")))
        }
        #[cfg(windows)]
        "reg-scan" => {
            let f = registry::scan(&reg_sources(a)?);
            Ok(json!({ "findings": f.iter().map(|x| x.to_json()).collect::<Vec<_>>() }))
        }
        #[cfg(windows)]
        "reg-clean" => {
            let ids = read_ids(a)?;
            let backup = a.get("backup").map(PathBuf::from);
            if let Some(b) = &backup {
                if !b.to_string_lossy().to_lowercase().ends_with(".reg") {
                    return Err(Fail::new("bad_args", "--backup precisa terminar em .reg"));
                }
            }
            registry::clean(&reg_sources(a)?, &ids, backup.as_deref(), a.flag("apply"))
        }
        "recycle-bin" => {
            if a.get("test-root").is_some() || a.get("root").is_some() {
                return Err(Fail::new("bad_args", "a Lixeira real não é usada em modo de teste"));
            }
            let mut r = recycle_run(a.flag("apply"), SystemTime::now())?;
            r["dry_run"] = json!(!a.flag("apply"));
            Ok(r)
        }
        "" | "help" => Ok(json!({ "commands": ["targets", "scan", "clean", "browsers", "reg-scan", "reg-clean", "recycle-bin"] })),
        other => Err(Fail::new("bad_args", format!("comando desconhecido: {other}"))),
    }
}

/// Runs one command and returns the process exit code and the JSON answer. Used by the .exe and by the Rust app.
pub fn execute(argv: &[String]) -> (i32, Value) {
    execute_watched(argv, &Watch::default())
}

/// The same, with progress and a way to stop.
pub fn execute_watched(argv: &[String], watch: &Watch) -> (i32, Value) {
    match run(&Args::parse(argv), watch) {
        Ok(mut v) => {
            if let Some(o) = v.as_object_mut() {
                o.insert("ok".into(), json!(true));
            }
            (0, v)
        }
        Err(f) => (1, json!({ "ok": false, "code": f.code, "error": f.msg })),
    }
}
