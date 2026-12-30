//! The DarkOS recovery module (PowerShell, shared with DarkOS itself): which copy to run, calling it, and reading
//! what it says. On an ordinary Windows the same module applies the changes one by one ("mods").
use dh_core::{proc, sys};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

#[derive(Clone)]
pub struct Env {
    pub darkos: bool,
    pub root: PathBuf,
    pub cli: PathBuf,
    pub version: u32,
}

fn version(text: &str) -> u32 {
    text.lines().take(40).find_map(|l| l.trim_start_matches('\u{feff}').trim().strip_prefix("# ModuleVersion:")?.split_whitespace().next()?.parse().ok()).unwrap_or(0)
}

fn copy(dir: &Path) -> Option<(u32, PathBuf)> {
    let cli = dir.join("DarkOS.Cli.ps1");
    let text = std::fs::read(dir.join("DarkOS.Recovery.psm1")).ok()?;
    cli.is_file().then(|| (version(&String::from_utf8_lossy(&text[..text.len().min(4000)])), cli))
}

/// Can only Windows and administrators write to these files and their folder? No answer counts as no.
fn trusted(dir: &Path) -> bool {
    let p = |f: &str| dir.join(f).display().to_string();
    let files = [dir.display().to_string(), p("DarkOS.Cli.ps1"), p("DarkOS.Recovery.psm1")];
    crate::ps(&["writers"], &json!({ "paths": files }), 60).is_ok_and(|o| o.contains("DHW-END") && !o.lines().any(|l| l.starts_with("DHW|")))
}

pub fn env() -> Result<Env, String> {
    let darkos = sys::is_darkos();
    let data = PathBuf::from(std::env::var_os("ProgramData").ok_or("ProgramData")?);
    let root = if darkos { data.join("DarkOS") } else { data.join(r"DarkHub\WinMods") };
    let mine = sys::bundled("electron/services/darkos/DarkOS.Cli.ps1").and_then(|p| copy(p.parent()?));
    let installed = darkos.then(|| root.join("bin")).filter(|d| d.is_dir()).and_then(|d| copy(&d).map(|c| (c, d)));
    // newest wins; on a tie, the installed one
    let pick = match (installed, mine) {
        (Some((i, d)), m) if m.as_ref().is_none_or(|m| i.0 >= m.0) => if trusted(&d) { Some(i) } else { m },
        (_, m) => m,
    };
    let (version, cli) = pick.ok_or("no-module")?;
    Ok(Env { darkos, root, cli, version })
}

enum Line {
    Progress(f32, String),
    Data(Value),
    Fail(String),
    Done,
}

fn line(l: &str) -> Option<Line> {
    let l = l.trim_end().trim_start_matches('\u{feff}');
    if let Some(p) = l.strip_prefix("DKPROG:") {
        let (n, m) = p.split_once('|')?;
        return Some(Line::Progress(n.trim().parse::<f32>().ok()?.clamp(0.0, 100.0) / 100.0, m.into()));
    }
    if let Some(j) = l.strip_prefix("DKJSON:") {
        return Some(serde_json::from_str(j).map_or_else(|e| Line::Fail(e.to_string()), Line::Data));
    }
    if let Some(f) = l.strip_prefix("DHFAIL|") {
        return Some(Line::Fail(f.into()));
    }
    (l == "DHDONE").then_some(Line::Done)
}

static CHANGING: Mutex<()> = Mutex::new(());

/// Runs one command. `minutes` is how long it may stay silent.
pub fn call(env: &Env, command: &str, args: &Value, minutes: u64, mut progress: impl FnMut(f32, &str)) -> Result<Value, String> {
    let changes = !command.starts_with("Get-");
    if changes && !sys::elevated() {
        return Err("administrator".into());
    }
    let _one = changes.then(|| CHANGING.lock());
    let _busy = changes.then(|| proc::Busy::new("uma mudança do DarkOS", "a DarkOS change"));
    let mut c = proc::powershell();
    c.arg("-File").arg(&env.cli).args(["-Command", command, "-ArgsJson"]);
    // Rust escapes the quotes of the JSON for the C runtime rules powershell.exe follows
    c.arg(args.to_string());
    if !env.darkos {
        c.arg("-Root").arg(&env.root).args(["-Mode", "Windows"]);
        if let Some(p) = sys::bundled("electron/services/darkos/policy/catalog.json") {
            c.arg("-CatalogPath").arg(p);
        }
    }
    let (mut data, mut fail, mut done) = (Value::Null, None, false);
    let r = proc::run(c, None, Duration::from_secs(minutes * 60), &AtomicBool::new(false), |l| match line(&l) {
        Some(Line::Progress(f, m)) => progress(f, &m),
        Some(Line::Data(v)) => data = v,
        Some(Line::Fail(m)) => fail = Some(m),
        Some(Line::Done) => done = true,
        None => {}
    });
    match (r, fail) {
        (_, Some(f)) => Err(f),
        (Ok(_), None) if done => Ok(data),
        (Ok(r), None) => Err(if r.stderr.trim().is_empty() { format!("exit {}", r.code.unwrap_or(-1)) } else { r.stderr.trim().chars().take(400).collect() }),
        (Err(proc::Stop::Cancelled), None) => Err("cancelled".into()),
        (Err(proc::Stop::Silent(e) | proc::Stop::NotStarted(e)), None) => Err(e),
    }
}

// ---------- what the module knows

#[derive(Clone, Default, Debug)]
pub struct Row {
    pub id: String,
    pub text: String,
    pub category: String,
    pub profiles: Vec<String>,
    pub security: bool,
    pub reboot: bool,
    pub reversible: bool,
    /// applied, reverted, failed, pending-reboot, notApplied or unknown
    pub status: String,
    pub error: String,
    /// The system already has this value, whoever set it. None: not asked yet.
    pub live: Option<bool>,
    pub absent: bool,
}
impl Row {
    pub fn on(&self) -> bool {
        self.status == "applied" || self.status == "pending-reboot"
    }
    /// We applied it and something put the old value back. What is not on this PC has nothing to put back.
    pub fn undone(&self) -> bool {
        self.status == "applied" && self.live == Some(false) && !self.absent
    }
    /// Applied, and nothing says otherwise.
    pub fn in_use(&self) -> bool {
        self.on() && !self.undone()
    }
}

fn strings(v: &Value) -> Vec<String> {
    crate::list(v).iter().filter_map(|s| s.as_str().map(String::from)).collect()
}

fn items(v: &Value, keys: &[&str]) -> Vec<Value> {
    if v.is_array() { crate::list(v) } else { keys.iter().find(|k| v[**k].is_array()).map(|k| crate::list(&v[*k])).unwrap_or_default() }
}

pub fn rows(catalog: &Value, manifest: &Value, status: &Value) -> Vec<Row> {
    let by = |v: Vec<Value>| -> HashMap<String, Value> { v.into_iter().filter_map(|x| Some((x["id"].as_str()?.to_string(), x))).collect() };
    let mut man = by(crate::list(&manifest["changes"]));
    let live = by(items(status, &["items"]));
    let error = |m: &Value| m["lastResult"]["error"].as_str().unwrap_or("").to_string();
    let mut out: Vec<Row> = items(catalog, &["changes", "catalog", "items"]).iter().filter(|c| c["id"].is_string()).map(|c| {
        let id = crate::text(c, "id").to_string();
        let m = man.remove(&id).unwrap_or(Value::Null);
        Row {
            text: crate::text(c, "description").into(),
            category: Some(crate::text(c, "category")).filter(|c| !c.is_empty()).unwrap_or("other").into(),
            profiles: strings(&c["profiles"]),
            security: c["securityRelated"] == true,
            reboot: c["rebootRequired"] == true,
            reversible: c["reversible"] != false,
            status: m["status"].as_str().unwrap_or("notApplied").into(),
            error: error(&m),
            live: live.get(&id).map(|l| l["live"] == true),
            absent: live.get(&id).is_some_and(|l| l["present"] == false),
            id,
        }
    }).collect();
    // recorded by an older version and gone from the catalogue
    let mut rest: Vec<_> = man.into_iter().collect();
    rest.sort_by(|a, b| a.0.cmp(&b.0));
    out.extend(rest.into_iter().map(|(id, m)| Row { text: id.clone(), id, category: "other".into(), status: m["status"].as_str().unwrap_or("unknown").into(), error: error(&m), ..Default::default() }));
    out
}

static TEXT: LazyLock<HashMap<&str, [String; 2]>> = LazyLock::new(|| serde_json::from_str(include_str!("../assets/darkos-text.json")).expect("checked by the tests"));

/// The module only speaks unaccented Portuguese (it must be ASCII). What is not in our list stays as it said.
pub fn translate(rows: &mut [Row], english: bool) {
    for r in rows {
        if let Some(t) = TEXT.get(r.id.as_str()) {
            r.text.clone_from(&t[usize::from(english)]);
        }
    }
}

/// Without administrator the module cannot open the registry of new users nor list the apps of the image, and answers "not in
/// effect" for what it could not see. That is no answer.
pub fn doubt(rows: &mut [Row]) {
    rows.iter_mut().filter(|r| r.live == Some(false)).for_each(|r| r.live = None);
}

/// (to apply, to undo) when switching to a profile.
pub fn diff<'a>(rows: &'a [Row], profile: &str) -> (Vec<&'a Row>, Vec<&'a Row>) {
    let has = |r: &&Row| r.profiles.iter().any(|p| p == profile);
    (rows.iter().filter(has).filter(|r| !r.on() && !r.absent).collect(), rows.iter().filter(|r| !has(r) && r.on() && !r.profiles.is_empty()).collect())
}

#[derive(Clone, Debug)]
pub struct App {
    pub name: String,
    pub restorable: bool,
    pub installed: bool,
}

pub fn apps(v: &Value) -> Vec<App> {
    items(v, &["apps", "packages", "removed"]).iter().map(|a| App { name: crate::text(a, "packageName").into(), restorable: a["restorable"] == true, installed: a["currentlyInstalled"] == true }).filter(|a| !a.name.is_empty()).collect()
}

/// What really happened to each item.
#[derive(Default, Debug, PartialEq)]
pub struct Summary {
    pub ok: usize,
    pub pending: usize,
    pub skipped: usize,
    pub failed: Vec<(String, String)>,
    /// Windows' tamper protection refused: only the user can turn it off.
    pub tamper: bool,
}

pub fn summary(v: &Value) -> Summary {
    let mut s = Summary::default();
    let mut l = items(v, &["results", "changes", "items"]);
    if l.is_empty() && v["id"].is_string() {
        l.push(v.clone());
    }
    for r in l {
        let e = crate::text(&r, "error");
        let verified = r["verified"] != false;
        s.tamper |= crate::text(&r, "reason") == "tamperProtection";
        if r["skipped"] == true || e.contains("ConfirmSecurity") {
            s.skipped += 1;
        } else if r["ok"] == true && verified {
            s.ok += 1;
        } else if r["ok"] == true && r["rebootRequired"] == true {
            s.pending += 1;
        } else {
            let id = [crate::text(&r, "id"), crate::text(&r, "packageName"), "?"].into_iter().find(|s| !s.is_empty()).unwrap_or("?");
            s.failed.push((id.into(), if e.is_empty() { "not verified".into() } else { e.into() }));
        }
    }
    s
}

pub fn label(s: &str) -> Option<String> {
    let s = s.trim();
    ((1..=80).contains(&s.chars().count()) && !s.chars().any(char::is_control)).then(|| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn module_output() {
        assert_eq!(version("\u{feff}# x\r\n# ModuleVersion: 24   (bump on change)\r\n"), 24);
        assert!(matches!(line("DKPROG:50|half\r"), Some(Line::Progress(f, m)) if f == 0.5 && m == "half"));
        assert!(matches!(line("DHFAIL|no"), Some(Line::Fail(_))) && matches!(line("DHDONE"), Some(Line::Done)) && line("WARNING: x").is_none());
        assert!(matches!(line("DKJSON:{bad"), Some(Line::Fail(_))));
    }
    #[test]
    fn joins_catalogue_record_and_live_state() {
        let cat = json!([{ "id": "a", "category": "gaming", "profiles": ["competitive"] }, { "id": "b", "category": "power", "profiles": ["darkosDefault"], "securityRelated": true }, { "id": "c", "profiles": ["competitive"] }]);
        let man = json!({ "changes": [{ "id": "b", "status": "applied" }, { "id": "old", "status": "failed", "lastResult": { "error": "x" } }] });
        let r = rows(&cat, &man, &json!([{ "id": "a", "live": true, "present": true }, { "id": "c", "present": false }]));
        assert_eq!(r.len(), 4);
        assert_eq!((r[0].live, r[0].on(), r[1].on(), r[2].absent, r[3].error.as_str()), (Some(true), false, true, true, "x"));
        let (a, u) = diff(&r, "competitive");
        assert_eq!((a.len(), a[0].id.as_str(), u.len(), u[0].id.as_str()), (1, "a", 1, "b"));
    }
    #[test]
    fn results_are_only_good_when_verified() {
        let s = summary(&json!([{ "id": "a", "ok": true, "verified": true }, { "id": "b", "ok": true, "verified": false, "rebootRequired": true }, { "id": "c", "ok": true, "verified": false }, { "id": "d", "ok": false, "error": "needs ConfirmSecurity" }, { "id": "e", "ok": false, "error": "x", "reason": "tamperProtection" }]));
        assert_eq!((s.ok, s.pending, s.skipped, s.failed.len(), s.tamper), (1, 1, 1, 2, true));
    }
    #[test]
    fn the_real_module_answers_read_commands() {
        let e = env().unwrap();
        assert!(e.version > 0);
        let c = call(&e, "Get-DarkOSCatalog", &json!({}), 2, |_, _| {}).unwrap();
        let r = rows(&c, &Value::Null, &Value::Null);
        let missing: Vec<_> = r.iter().filter(|r| !r.text.starts_with('[') && !TEXT.contains_key(r.id.as_str())).map(|r| &r.id).collect();
        assert!(missing.is_empty(), "no text for {missing:?}");
        assert!(r.len() > 100 && r.iter().all(|r| !r.text.is_empty()), "{}", r.len());
        assert!(call(&e, "Get-Nothing", &json!({}), 1, |_, _| {}).is_err());
        // changing anything without administrator is refused before the module even starts
        if !sys::elevated() {
            assert_eq!(call(&e, "Invoke-DarkOSChange", &json!({}), 1, |_, _| {}).unwrap_err(), "administrator");
        }
    }
}
