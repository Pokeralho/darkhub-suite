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

/// The catalogue of DarkHub, when it is the one that counts: Windows without DarkOS, a DarkOS that lost its own, and one of the
/// same version as our update package, for ours came later with the same ways in and back. An older DarkOS keeps its own, which
/// says what was done there, until the update brings ours.
fn catalog(darkos: bool, root: &Path) -> Option<PathBuf> {
    let version = |p: PathBuf| std::fs::read(p).ok().and_then(|b| serde_json::from_str::<Value>(String::from_utf8_lossy(&b).trim_start_matches('\u{feff}')).ok()).map(|v| ["darkosVersion", "version"].map(|k| crate::text(&v, k)).concat());
    let same = || version(root.join(r"Recovery\manifest.json")).is_some_and(|v| !v.is_empty() && Some(v) == sys::bundled("electron/services/darkos/update/update.json").and_then(version));
    if darkos && root.join(r"Recovery\policy\catalog.json").is_file() && !same() {
        return None;
    }
    sys::bundled("electron/services/darkos/policy/catalog.json")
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
    }
    if let Some(p) = catalog(env.darkos, &env.root) {
        c.arg("-CatalogPath").arg(p);
    }
    // what DarkOS keeps in the profile of new accounts also goes to who is at the desktop, not to who gave the password
    if let Some(p) = dh_core::user::at_desktop().filter(|_| env.darkos && env.version >= 14) {
        c.arg("-Person").arg(p);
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
    /// Works, but not for this PC: the profiles leave it out (hibernation of a laptop, power plan of a Ryzen of two dies).
    pub unfit: bool,
    /// Belongs to an account: on DarkOS it is kept in the profile of new ones, and also goes to who is at the desktop.
    pub fresh: bool,
    /// In effect in the account at the desktop. None: not of that kind, or nobody there.
    pub mine: Option<bool>,
    /// Undone on this PC, and this account still has it.
    pub left: bool,
}
impl Row {
    pub fn on(&self) -> bool {
        self.status == "applied" || self.status == "pending-reboot"
    }
    /// We applied it and something put the old value back. What is not on this PC has nothing to put back.
    pub fn undone(&self) -> bool {
        self.status == "applied" && self.live == Some(false) && self.mine != Some(true) && !self.absent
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
            // in effect now: the restart it waited for has happened
            status: m["status"].as_str().map(|s| if s == "pending-reboot" && live.get(&id).is_some_and(|l| l["live"] == true) { "applied" } else { s }).unwrap_or("notApplied").into(),
            error: error(&m),
            live: live.get(&id).map(|l| l["live"] == true),
            absent: live.get(&id).is_some_and(|l| l["present"] == false),
            unfit: live.get(&id).is_some_and(|l| l["unfit"] == true),
            fresh: c["scope"] == "defaultUser",
            mine: live.get(&id).and_then(|l| l["account"].as_bool()),
            left: live.get(&id).is_some_and(|l| l["left"] == true),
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
    let has = |r: &&Row| !r.unfit && r.profiles.iter().any(|p| p == profile);
    (rows.iter().filter(has).filter(|r| !r.on() && !r.absent).collect(), rows.iter().filter(|r| !has(r) && r.on() && !r.profiles.is_empty()).collect())
}

#[derive(Clone, Debug)]
pub struct App {
    pub name: String,
    pub restorable: bool,
    pub installed: bool,
    /// No copy on this PC: it comes from the Microsoft Store.
    pub store: bool,
}

pub fn apps(v: &Value) -> Vec<App> {
    items(v, &["apps", "packages", "removed"]).iter().map(|a| App { name: crate::text(a, "packageName").into(), restorable: a["restorable"] == true, installed: a["currentlyInstalled"] == true, store: a["preserved"] == false }).filter(|a| !a.name.is_empty()).collect()
}

/// What really happened to each item.
#[derive(Default, Debug, PartialEq)]
pub struct Summary {
    pub ok: usize,
    pub pending: usize,
    pub skipped: usize,
    pub failed: Vec<(String, String)>,
    /// It was already like that.
    pub same: bool,
    /// Windows' tamper protection refused: only the user can turn it off.
    pub tamper: bool,
}

pub fn summary(v: &Value) -> Summary {
    let mut s = Summary::default();
    let mut l = items(v, &["results", "changes", "items"]);
    if l.is_empty() && v["ok"] == false && !crate::text(v, "error").is_empty() {
        l.push(json!({ "id": "DarkOS", "ok": false, "error": v["error"] })); // the command itself said no
    } else if l.is_empty() && v["ok"] == true && (v["results"].is_array() || v["noop"] == true) {
        s.same = true;
    } else if l.is_empty() && v["id"].is_string() {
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
        let s = summary(&json!({ "ok": false, "error": "Snapshot nao encontrado: x" }));
        assert_eq!(s.failed, [("DarkOS".to_string(), "Snapshot nao encontrado: x".to_string())], "the reason is not lost");
        for v in [json!({ "ok": true, "id": "x", "results": [] }), json!({ "ok": true, "noop": true, "results": [] })] {
            assert_eq!(summary(&v), Summary { same: true, ..Default::default() });
        }
        assert_eq!(summary(&Value::Null), Summary::default(), "no answer is not good news");
    }
    /// docs/darkos/INTEGRATION.md: what the image of DarkOS counts on.
    #[test]
    fn the_contract_with_the_image() {
        let read = |p: &str| std::fs::read_to_string(sys::bundled(p).unwrap()).unwrap();
        let module = read("electron/services/darkos/DarkOS.Recovery.psm1");
        assert!(module.is_ascii(), "Windows PowerShell reads a file without BOM as ANSI");
        assert!(module.lines().nth(1).unwrap().starts_with("# ModuleVersion: "));
        let update: Value = serde_json::from_str(&read("electron/services/darkos/update/update.json")).unwrap();
        assert!(module.contains(&format!("'{}'", crate::text(&update, "version"))), "a new image is born with the version of the update");
        let cat = crate::list(&serde_json::from_str::<Value>(read("electron/services/darkos/policy/catalog.json").trim_start_matches('\u{feff}')).unwrap());
        let known = |id: &Value| cat.iter().any(|c| c["id"] == *id);
        for l in [&update["add"], &update["reapply"], &update["retire"], &update["theme"]["add"], &update["theme"]["retire"]] {
            assert!(!crate::list(l).is_empty() && crate::list(l).iter().all(known), "{l}");
        }
        // Windows does not read these two, and the third is what it already does
        for id in ["perf.powerThrottling.off", "ui.widgets.taskbar.off", "perf.prioritySeparation.foreground"] {
            assert!(cat.iter().any(|c| c["id"] == id && crate::list(&c["profiles"]).is_empty()), "{id}");
        }
        let pins = cat.iter().find(|c| c["id"] == "ui.start.pins").unwrap().to_string();
        assert!(pins.contains("DarkHub.lnk"));
        let r = rows(&json!(cat), &Value::Null, &Value::Null);
        assert!(r.iter().any(|r| r.id == "ui.taskbar.left" && r.fresh) && r.iter().any(|r| r.id == "ui.light" && !r.fresh), "the page says which ones belong to an account");
        assert!(version(&module) >= 14 && read("electron/services/darkos/DarkOS.Cli.ps1").contains("[string]$Person"), "the account at the desktop");
        // where the installer puts them, and the argument of the first logon
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let nsi = std::fs::read_to_string(root.join("installer.nsi")).unwrap();
        for x in [r"$PROGRAMFILES64\DarkHub", r"$SMPROGRAMS\DarkHub.lnk", "DarkHub.exe"] {
            assert!(nsi.contains(x), "{x}");
        }
        assert!(std::fs::read_to_string(root.join("app/src/shell.rs")).unwrap().contains(r#"DRIVERS: &str = "--drivers""#));
    }

    /// A folder of ours with the fake Windows of the module (`-DryRun`): nothing on this PC changes.
    struct Fake(PathBuf, PathBuf);
    impl Fake {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("dh-dk-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("Recovery")).unwrap();
            Self(root, sys::bundled("electron/services/darkos/DarkOS.Cli.ps1").unwrap())
        }
        fn put(&self, f: &str, v: &Value) {
            std::fs::write(self.0.join(f), v.to_string()).unwrap();
        }
        fn ask(&self, command: &str, args: Value) -> Result<Value, String> {
            self.on(command, args, "DarkOS")
        }
        fn on(&self, command: &str, args: Value, mode: &str) -> Result<Value, String> {
            self.with(command, args, mode, "")
        }
        /// `who`: the account at the desktop.
        fn with(&self, command: &str, args: Value, mode: &str, who: &str) -> Result<Value, String> {
            let mut c = proc::powershell();
            c.arg("-File").arg(&self.1).args(["-DryRun", "-Command", command, "-ArgsJson"]).arg(args.to_string()).arg("-Root").arg(&self.0).args(["-Mode", mode]);
            c.arg("-CatalogPath").arg(self.1.with_file_name("policy").join("catalog.json"));
            if !who.is_empty() {
                c.args(["-Person", who]);
            }
            let (mut data, mut fail) = (Value::Null, None);
            proc::run(c, None, Duration::from_secs(120), &AtomicBool::new(false), |l| match line(&l) {
                Some(Line::Data(v)) => data = v,
                Some(Line::Fail(e)) => fail = Some(e),
                _ => {}
            }).map_err(|_| "stopped")?;
            fail.map_or(Ok(data), Err)
        }
    }
    const ANA: &str = "S-1-5-21-1-2-3-1001";
    const BIA: &str = "S-1-5-21-1-2-3-1002";
    const NEW: &str = "DARKOS_DEFUSER_DRYRUN";
    /// A made-up registry: `at` is an account, `NEW` (the profile of new accounts) or empty (the PC).
    struct Reg(serde_json::Map<String, Value>);
    impl Reg {
        fn key(at: &str, path: &str, name: &str) -> String {
            let hive = if at.starts_with("S-1-") { "Users" } else { "LocalMachine" };
            let sub = path.split_once(r":\").map_or(path, |p| p.1);
            if at.is_empty() { format!(r"{hive}\{sub}::{name}") } else { format!(r"{hive}\{at}\{sub}::{name}") }
        }
        fn load(f: &Fake) -> Self {
            Self(serde_json::from_slice::<Value>(&std::fs::read(f.0.join("dryrun-state.json")).unwrap()).unwrap()["registry"].as_object().cloned().unwrap_or_default())
        }
        fn save(self, f: &Fake) {
            f.put("dryrun-state.json", &json!({ "registry": self.0, "users": [ANA, BIA, "S-1-5-18"], "services": {}, "tasks": {}, "appx": {}, "appxProvisioned": {}, "powerActive": "", "powerSchemes": [], "files": {}, "hiveLoaded": {} }));
        }
        fn set(&mut self, at: &str, path: &str, name: &str, v: Value) {
            let kind = if v.is_string() { "String" } else { "DWord" };
            self.0.insert(Self::key(at, path, name), json!({ "value": v, "type": kind }));
        }
        fn get(&self, at: &str, path: &str, name: &str) -> Value {
            self.0.get(&Self::key(at, path, name)).map_or(Value::Null, |v| v["value"].clone())
        }
        /// What a change writes, there.
        fn apply(&mut self, at: &str, id: &str) {
            for e in entries(id) {
                if e["delete"] == true { self.0.remove(&Self::key(at, crate::text(&e, "path"), crate::text(&e, "name"))); } else { self.set(at, crate::text(&e, "path"), crate::text(&e, "name"), e["value"].clone()) }
            }
        }
    }
    fn entries(id: &str) -> Vec<Value> {
        static CAT: LazyLock<Vec<Value>> = LazyLock::new(|| crate::list(&serde_json::from_str::<Value>(std::fs::read_to_string(sys::bundled("electron/services/darkos/policy/catalog.json").unwrap()).unwrap().trim_start_matches('\u{feff}')).unwrap()));
        crate::list(&CAT.iter().find(|c| c["id"] == id).unwrap_or_else(|| panic!("{id}"))["apply"]["entries"])
    }
    /// In use since the image, as its record says it: what the profile had, and not a word about the account.
    fn since_the_image(id: &str, was: &[Value]) -> Value {
        let e: Vec<Value> = entries(id).iter().zip(was).map(|(e, w)| json!({ "path": e["path"], "name": e["name"], "existed": !w.is_null(), "value": w, "type": e["type"] })).collect();
        json!({ "id": id, "status": "applied", "lastResult": { "ts": "2026-12-01T10:00:00Z", "action": "apply", "source": "provisioning" }, "originalState": { "entries": e } })
    }
    fn record(changes: Vec<Value>) -> Value {
        json!({ "darkosVersion": "1.0.0", "activeProfile": "none", "changes": changes, "snapshots": [], "history": [] })
    }
    const ADV: &str = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
    const MOUSE: &str = r"HKCU:\Control Panel\Mouse";
    const RUN: &str = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run";
    const THEMES: &str = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    const CDM: &str = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager";
    const SEARCH: &str = r"HKLM:\SOFTWARE\Policies\Microsoft\Windows\Windows Search";

    /// The image wrote its choices in the first account too, and undoing them only changed the profile of new ones.
    #[test]
    fn an_undo_reaches_who_is_at_the_desktop_and_no_choice_of_theirs() {
        let ids = ["ui.taskbar.left", "ui.explorer.showExt", "ui.explorer.thisPc", "gaming.mouseAccel.off", "onedrive.preventSetup.defaultUser", "ui.explorer.showHidden", "ui.transparency.on"];
        let was: [&[Value]; 7] = [&[Value::Null], &[Value::Null], &[json!(2)], &[json!("1"), json!("6"), json!("10")], &[json!("setup.exe")], &[Value::Null], &[json!(1)]];
        let make = |f: &Fake| {
            f.put("Recovery/manifest.json", &record(ids.iter().zip(was).map(|(id, w)| since_the_image(id, w)).collect()));
            let mut g = Reg(Default::default());
            for at in [NEW, ANA, BIA] {
                ids.iter().for_each(|id| g.apply(at, id));
            }
            g.set(ANA, ADV, "HideFileExt", json!(1));
            g.set(ANA, MOUSE, "MouseThreshold1", json!("4"));
            g.set(ANA, ADV, "Hidden", json!("1")); // the same number, but not what DarkOS writes
            g.save(f);
        };
        let account = |g: &Reg, at| [(ADV, "TaskbarAl"), (ADV, "HideFileExt"), (ADV, "LaunchTo"), (MOUSE, "MouseSpeed"), (MOUSE, "MouseThreshold1"), (MOUSE, "MouseThreshold2"), (RUN, "OneDriveSetup"), (ADV, "Hidden"), (THEMES, "EnableTransparency")].map(|(p, n)| g.get(at, p, n));
        let f = Fake::new("desk");
        make(&f);
        let before = Reg::load(&f);
        let see = |who| rows(&json!(ids.map(|id| json!({ "id": id, "scope": "defaultUser" }))), &f.ask("Get-DarkOSManifest", json!({})).unwrap(), &f.with("Get-DarkOSStatus", json!({ "Id": ids }), "DarkOS", who).unwrap());
        assert_eq!(see(ANA).iter().map(|r| (r.live, r.mine, r.left)).collect::<Vec<_>>(), [true, false, true, false, true, true, true].map(|m| (Some(true), Some(m), false)), "each place says how it is");
        assert!(see("").iter().all(|r| r.mine.is_none() && r.live == Some(true)));
        let undo = json!({ "Id": ids, "Action": "Revert" });
        assert_eq!(summary(&f.with("Invoke-DarkOSChange", undo.clone(), "DarkOS", ANA).unwrap()).ok, 7);
        let g = Reg::load(&f);
        let profile = json!([null, null, 2, "1", "6", "10", "setup.exe", null, 0]);
        assert_eq!(json!(account(&g, NEW)), profile);
        assert_eq!(json!(account(&g, ANA)), json!([null, 1, 2, "1", "4", "10", null, "1", 0]), "the choices stay, and OneDrive does not set itself up again");
        assert_eq!(account(&g, BIA), account(&before, BIA), "nobody else");
        // the other one signs in: it is still there for them, and only they can take it back
        assert!(see(ANA).iter().all(|r| !r.left && !r.on()), "{:?}", see(ANA));
        assert_eq!(see(BIA).iter().map(|r| r.left).collect::<Vec<_>>(), [true, true, true, true, false, true, true], "what is only deleted leaves nothing to take back");
        let one = |id: &str, a: &str, who| assert_eq!(summary(&f.with("Invoke-DarkOSChange", json!({ "Id": [id], "Action": a }), "DarkOS", who).unwrap()).ok, 1);
        let see = |at, name| Reg::load(&f).get(at, ADV, name);
        one(ids[2], "Revert", BIA);
        assert_eq!(see(BIA, "LaunchTo"), 2);
        // applied over what the image left there: that is not what was there before
        one(ids[0], "Apply", BIA);
        one(ids[0], "Revert", ANA);
        assert_eq!(see(BIA, "TaskbarAl"), 0, "undone by the other one");
        one(ids[0], "Revert", BIA);
        assert_eq!(see(BIA, "TaskbarAl"), Value::Null);
        // applied by one, undone by the other: each one has their own back
        let mut g = Reg::load(&f);
        g.set(ANA, ADV, "TaskbarAl", json!(1));
        g.save(&f);
        one(ids[0], "Apply", ANA);
        one(ids[0], "Revert", BIA);
        assert_eq!(see(ANA, "TaskbarAl"), 0);
        one(ids[0], "Revert", ANA);
        assert_eq!(see(ANA, "TaskbarAl"), 1);
        // nobody at the desktop, one who is not signed in, and what is no person: only the profile, as always
        for who in ["", "S-1-5-21-9-9-9-1009", "S-1-5-18"] {
            let f = Fake::new("nobody");
            make(&f);
            let mut g = Reg::load(&f);
            g.set(who, ADV, "TaskbarAl", json!(0));
            g.save(&f);
            assert_eq!(summary(&f.with("Invoke-DarkOSChange", undo.clone(), "DarkOS", who).unwrap()).ok, 7);
            let g = Reg::load(&f);
            assert_eq!(g.get(who, ADV, "TaskbarAl"), 0, "{who:?}");
            assert_eq!((json!(account(&g, NEW)), account(&g, ANA), account(&g, BIA)), (profile.clone(), account(&before, ANA), account(&before, BIA)), "{who:?}");
        }
    }
    /// Applying reaches the account as well, and what was in it comes back exactly, whichever way the undo is asked for.
    #[test]
    fn what_we_write_in_the_account_goes_back_as_it_was() {
        let f = Fake::new("back");
        let ids = ["ui.taskbar.left", "ui.theme.dark", "ui.explorer.thisPc", "ui.explorer.showExt", "ui.explorer.showHidden"];
        // the last one is in use since the image; the one before was undone when that did not reach the account
        let mut old = since_the_image(ids[3], &[json!(1)]);
        old["status"] = json!("reverted");
        f.put("Recovery/manifest.json", &record(vec![old, since_the_image(ids[4], &[json!(2)])]));
        let mut g = Reg(Default::default());
        g.set(ANA, ADV, "TaskbarAl", json!(1));
        g.apply(ANA, ids[1]); // dark by choice
        g.apply(ANA, ids[3]);
        g.apply(NEW, ids[4]);
        g.set(ANA, ADV, "Hidden", json!(2)); // hidden again by choice
        g.save(&f);
        let run = |c: &str, a: Value| summary(&f.with(c, a, "DarkOS", ANA).unwrap());
        let act = |ids: &[&str], a: &str| run("Invoke-DarkOSChange", json!({ "Id": ids, "Action": a }));
        let left = || crate::list(&f.with("Get-DarkOSStatus", json!({ "Id": [ids[3]] }), "DarkOS", ANA).unwrap())[0]["left"] == true;
        let now = || {
            let g = Reg::load(&f);
            json!([(ADV, "TaskbarAl"), (THEMES, "AppsUseLightTheme"), (THEMES, "SystemUsesLightTheme"), (ADV, "LaunchTo"), (ADV, "HideFileExt"), (ADV, "Hidden")].map(|(p, n)| g.get(ANA, p, n)))
        };
        let first = now();
        assert_eq!(first, json!([1, 0, 0, null, 0, 2]));
        assert!(left());
        assert_eq!(act(&ids[..3], "Apply").ok, 3);
        assert_eq!(now(), json!([0, 0, 0, 1, 0, 2]));
        assert_eq!(act(&ids[..3], "Revert").ok, 3);
        assert_eq!(now(), first, "one by one");
        // again, and this time the person changes one of them before everything is undone
        assert_eq!(act(&ids[..3], "Apply").ok, 3);
        let mut g = Reg::load(&f);
        g.set(ANA, ADV, "LaunchTo", json!(3));
        g.save(&f);
        run("Restore-DarkOSProfile", json!({}));
        assert_eq!(now(), json!([1, 0, 0, 3, 1, 2]), "and what an older DarkHub left behind goes too");
        assert!(!left());
        let mut g = Reg::load(&f);
        g.apply(ANA, ids[3]); // now it is their choice
        g.save(&f);
        run("Restore-DarkOSProfile", json!({}));
        assert_eq!(now()[4], 0);
        // a profile does not write over a choice in what is in use already; asking for that very change does, and it goes back
        let mut g = Reg::load(&f);
        g.set(ANA, ADV, "Hidden", json!(2));
        g.save(&f);
        run("Invoke-DarkOSChange", json!({ "Id": [ids[4]], "Action": "Apply" }));
        let mut g = Reg::load(&f);
        assert_eq!(g.get(ANA, ADV, "Hidden"), 1);
        g.set(ANA, ADV, "Hidden", json!(0));
        g.save(&f);
        run("Set-DarkOSProfile", json!({ "Profile": "darkosDefault" }));
        assert_eq!((now()[5].clone(), now()[0].clone()), (json!(0), json!(0)), "the rest of the profile reaches the account");
        act(&[ids[4]], "Apply");
        assert_eq!(now()[5], 1);
        act(&[ids[4]], "Revert");
        assert_eq!(now()[5], 0);
        // the other way back: a point from before the profile
        let snap = json!({ "id": "p", "activeProfile": "none", "changes": [] });
        f.put("Recovery/p.json", &snap);
        let mut m = f.ask("Get-DarkOSManifest", json!({})).unwrap();
        m["snapshots"] = json!([{ "id": "p", "label": "p", "ts": "", "path": "p.json" }]);
        f.put("Recovery/manifest.json", &m);
        run("Restore-DarkOSSnapshot", json!({ "Id": "p" }));
        assert_eq!(now(), json!([1, 0, 0, 3, 0, 0]));
        assert!(Reg::load(&f).0.keys().all(|k| !k.contains(BIA)), "nobody else, ever");
    }
    /// Two changes write one value. Undone in the order they were applied, it stayed as DarkOS had it.
    #[test]
    fn a_value_of_two_changes_ends_as_it_was_before_both() {
        for (a, b, path, name) in [("privacy.startWebSearch.off", "privacy.webSearch.policy", SEARCH, "ConnectedSearchUseWeb"), ("privacy.contentSuggestions.off", "ui.notifications.quieter", CDM, "SubscribedContent-338389Enabled")] {
            let user = path == CDM;
            let places: &[&str] = if user { &[NEW, ANA] } else { &[""] };
            for (first, second) in [(a, b), (b, a)] {
                // recorded by the image (the second one found what the first wrote), and applied now
                for image in [true, false] {
                    let f = Fake::new("two");
                    let mut g = Reg(Default::default());
                    let run = |id: &str, act: &str| assert_eq!(summary(&f.with("Invoke-DarkOSChange", json!({ "Id": [id], "Action": act }), "DarkOS", ANA).unwrap()).ok, 1, "{id} {act}");
                    if image {
                        let was = |id: &str, v: Value| since_the_image(id, &entries(id).iter().map(|e| if e["name"] == name { v.clone() } else { Value::Null }).collect::<Vec<_>>());
                        f.put("Recovery/manifest.json", &record(vec![was(a, json!(1)), was(b, json!(0))]));
                        places.iter().for_each(|p| [a, b].iter().for_each(|id| g.apply(p, id)));
                        g.save(&f);
                    } else {
                        places.iter().enumerate().for_each(|(n, p)| g.set(p, path, name, json!(1 + n))); // each place had its own
                        g.save(&f);
                        run(a, "Apply");
                        run(b, "Apply");
                    }
                    let now = || places.iter().map(|p| Reg::load(&f).get(p, path, name)).collect::<Vec<_>>();
                    let before: Vec<Value> = places.iter().enumerate().map(|(n, _)| json!(if image { 1 } else { 1 + n })).collect();
                    run(first, "Revert");
                    assert!(now().iter().all(|v| *v == 0), "{second} still needs it: {:?}", now());
                    if !image {
                        run(second, "Apply"); // it is on already: nothing to do, and nothing to forget
                    }
                    run(second, "Revert");
                    assert_eq!(now(), before, "{first}, then {second}; image: {image}");
                    // the record is right for the next time as well
                    if !image {
                        [first, second].iter().for_each(|id| run(id, "Apply"));
                        [first, second].iter().for_each(|id| run(id, "Revert"));
                        assert_eq!(now(), before);
                    }
                }
            }
        }
        // one in use, and the person with a value of their own: the other, applied and undone there, gives that one back
        let f = Fake::new("own");
        f.put("Recovery/manifest.json", &record(vec![since_the_image("ui.notifications.quieter", &[Value::Null, json!(1), Value::Null])]));
        let mut g = Reg(Default::default());
        g.apply(NEW, "ui.notifications.quieter");
        g.set(ANA, CDM, "SubscribedContent-338389Enabled", json!(7));
        g.save(&f);
        for (act, is) in [("Apply", 0), ("Revert", 7)] {
            f.with("Invoke-DarkOSChange", json!({ "Id": ["privacy.contentSuggestions.off"], "Action": act }), "DarkOS", ANA).unwrap();
            assert_eq!([NEW, ANA].map(|at| Reg::load(&f).get(at, CDM, "SubscribedContent-338389Enabled")), [json!(0), json!(is)], "{act}");
        }
        // the first of them was undone by a module that did not pass on what it had recorded
        let f = Fake::new("half14");
        let one = |id: &str, v: Value| since_the_image(id, &[Value::Null, v]);
        let (mut a, b) = (one("privacy.startWebSearch.off", json!(1)), one("privacy.webSearch.policy", json!(0)));
        a["status"] = json!("reverted");
        a["lastResult"]["ts"] = json!("2026-12-05T10:00:00Z");
        f.put("Recovery/manifest.json", &record(vec![a, b]));
        let mut g = Reg(Default::default());
        g.apply("", "privacy.webSearch.policy");
        g.save(&f);
        f.ask("Invoke-DarkOSChange", json!({ "Id": ["privacy.webSearch.policy"], "Action": "Revert" })).unwrap();
        assert_eq!(Reg::load(&f).get("", SEARCH, "ConnectedSearchUseWeb"), 1);
    }
    /// The functions that write in the real registry, on two folders of a key of this test, which it deletes: the kinds of value
    /// come back as they were, and an account that refuses leaves nothing half done.
    #[test]
    fn real_values_go_back_with_their_kind() {
        let f = Fake::new("real");
        Reg(Default::default()).save(&f);
        let key = format!(r"Software\DarkHub-Test-DK-{}", std::process::id());
        let me = dh_core::user::me().unwrap();
        let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
        let ana = hkcu.create_subkey(format!(r"{key}\{ANA}\Control Panel\Mouse")).unwrap().0;
        ana.set_value("MouseSpeed", &1u32).unwrap(); // a number where Windows has text
        ana.set_value("MouseThreshold1", &"6").unwrap();
        let module = f.1.with_file_name("DarkOS.Recovery.psm1");
        let mut c = proc::powershell();
        c.args(["-Command", &format!(
            "$ErrorActionPreference='Stop'; Import-Module '{}'; Set-DarkOSEnvironment -Root '{}' -DryRun -Mode DarkOS -CatalogPath '{}' -Person '{ANA}' | Out-Null; \
             & (Get-Module DarkOS.Recovery) {{ $script:real = New-DkRealBackend; $script:under = '{me}\\{key}\\'; $script:no = $false; $b = $script:DK.Backend; \
               $b['RegGet'] = {{ param($h,$p,$n) & $script:real['RegGet'] 'Users' ($script:under + $p) $n }}; \
               $b['RegRemove'] = {{ param($h,$p,$n) & $script:real['RegRemove'] 'Users' ($script:under + $p) $n }}; \
               $b['RegSet'] = {{ param($h,$p,$n,$t,$v) if ($script:no -and $p -like 'S-1-*' -and $n -eq 'MouseThreshold2') {{ if ($script:no -eq 'loud') {{ throw 'refused' }}; return }}; & $script:real['RegSet'] 'Users' ($script:under + $p) $n $t $v }} }}; \
             $do = {{ param($a) $r = @(Invoke-DarkOSChange -Id 'gaming.mouseAccel.off' -Action $a)[0]; $l = Get-ItemProperty 'HKCU:\\{key}\\{ANA}\\Control Panel\\Mouse'; \
               \"$($r.ok) $($l.MouseSpeed) $($l.MouseSpeed.GetType().Name) $($l.MouseThreshold1) [$($l.MouseThreshold2)]\" }}; \
             & $do Apply; & $do Revert; foreach ($how in 'loud','quiet') {{ & (Get-Module DarkOS.Recovery) {{ param($x) $script:no = $x }} $how; & $do Apply }}",
            module.display(), f.0.display(), f.1.with_file_name("policy").join("catalog.json").display())]);
        let mut out = vec![];
        let ended = proc::run(c, None, Duration::from_secs(120), &AtomicBool::new(false), |l| out.push(l.trim().to_string()));
        let _ = hkcu.delete_subkey_all(&key);
        assert!(ended.is_ok_and(|r| r.code == Some(0)), "{out:?}");
        assert_eq!(out, ["True 0 String 0 [0]", "True 1 Int32 6 []", "False 1 Int32 6 []", "False 1 Int32 6 []"]);
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    /// A power cut leaves the record empty or cut in half. An empty new one would forget how to undo everything.
    #[test]
    fn a_damaged_record_gives_way_to_the_one_before_it() {
        let f = Fake::new("bak");
        let good = json!({ "darkosVersion": "1.0.0", "activeProfile": "none", "changes": [{ "id": "a", "status": "applied" }], "snapshots": [], "history": [] });
        f.put("Recovery/manifest.json.bak", &good);
        for bad in ["", "{\"changes\":[{\"id\""] {
            std::fs::write(f.0.join("Recovery/manifest.json"), bad).unwrap();
            let m = f.ask("Get-DarkOSManifest", json!({})).unwrap();
            assert_eq!((crate::text(&m, "darkosVersion"), crate::list(&m["changes"]).len()), ("1.0.0", 1), "{bad:?}");
        }
        std::fs::remove_file(f.0.join("Recovery/manifest.json.bak")).unwrap();
        assert!(f.ask("Get-DarkOSManifest", json!({})).is_err(), "no copy: it says so and writes nothing over it");
        assert!(std::fs::read_to_string(f.0.join("Recovery/manifest.json")).unwrap().starts_with("{\"changes"));
    }
    /// An antivirus that has the record open is no damage: with the copy in its place, the next change would forget the last one.
    #[test]
    fn a_record_in_use_is_waited_for() {
        use std::os::windows::fs::OpenOptionsExt;
        let f = Fake::new("busy");
        let one = |id: &str| json!({ "darkosVersion": "1.1.0", "activeProfile": "none", "changes": [{ "id": id, "status": "applied" }], "snapshots": [], "history": [] });
        f.put("Recovery/manifest.json", &one("new"));
        f.put("Recovery/manifest.json.bak", &one("old"));
        let hold = |share| std::fs::OpenOptions::new().read(true).share_mode(share).open(f.0.join("Recovery/manifest.json")).unwrap();
        let file = hold(0); // nobody else may even read
        assert!(f.ask("Get-DarkOSManifest", json!({})).is_err());
        drop(file);
        assert_eq!(f.ask("Get-DarkOSManifest", json!({})).unwrap()["changes"][0]["id"], "new");
    }
    /// A profile takes minutes. A power cut, or an error in the middle, must not forget what the first items were like.
    #[test]
    fn a_batch_that_stops_halfway_is_on_record() {
        let f = Fake::new("half");
        let mut c = proc::powershell();
        let module = f.1.with_file_name("DarkOS.Recovery.psm1");
        c.args(["-Command", &format!(
            "$ErrorActionPreference='Stop'; Import-Module '{}'; $m='{root}\\Recovery\\manifest.json'; \
             Set-DarkOSEnvironment -Root '{root}' -DryRun -CatalogPath '{}' | Out-Null; $s=@{{n=0}}; \
             & (Get-Module DarkOS.Recovery) {{ $script:DK.SaveEvery = -1; $script:DK.Backend['TaskGet'] = {{ param($p,$n) if ($n -eq 'QueueReporting') {{ throw 'boom' }}; @{{ state='Ready'; exists=$true }} }} }}; \
             Set-DarkOSEnvironment -ProgressHandler {{ if (Test-Path $m) {{ $s.n = [math]::Max($s.n, @((Get-Content -Raw $m | ConvertFrom-Json).changes).Count) }} }} | Out-Null; \
             try {{ Invoke-DarkOSChange -Id 'privacy.copilot.off','privacy.recall.off','task.wer.queuereporting.disabled' -Action Apply | Out-Null; 'whole' }} catch {{ 'stopped' }}; \
             $r = Get-DarkOSManifest; \"$($s.n) $(@($r.changes).Count) $($r.history[-1].ok)\"",
            module.display(), f.1.with_file_name("policy").join("catalog.json").display(), root = f.0.display())]);
        let mut out = vec![];
        proc::run(c, None, Duration::from_secs(120), &AtomicBool::new(false), |l| out.push(l.trim().to_string())).unwrap_or_else(|_| panic!("{out:?}"));
        assert_eq!(out, ["stopped", "2 2 False"], "saved on the way, and again at the end");
    }
    /// Outside DarkOS an undo gives back what the person had, also when it is what the change writes, and what they chose after an undo.
    #[test]
    fn an_undo_outside_darkos_gives_back_what_was_there() {
        let (f, id) = (Fake::new("mine"), "privacy.location.off");
        let (path, name) = (r"HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location", "Value");
        Reg(Default::default()).save(&f);
        for (n, had) in ["Allow", "Deny", "Allow"].into_iter().enumerate() {
            let mut reg = Reg::load(&f);
            reg.set("", path, name, json!(had));
            reg.save(&f);
            for (action, then) in [("Apply", "Deny"), ("Revert", had)] {
                assert_eq!(summary(&f.on("Invoke-DarkOSChange", json!({ "Id": [id], "Action": action }), "Windows").unwrap()).ok, 1);
                assert_eq!(Reg::load(&f).get("", path, name), then, "{n} {action}");
            }
        }
    }
    /// Three items left the profiles because they do nothing. Who has them keeps them, can undo them, and then they are gone.
    #[test]
    fn what_left_the_profiles_can_still_be_undone() {
        let three = ["perf.powerThrottling.off", "ui.widgets.taskbar.off", "perf.prioritySeparation.foreground"];
        let cat = std::fs::read_to_string(sys::bundled("electron/services/darkos/policy/catalog.json").unwrap()).unwrap();
        let cat = crate::list(&serde_json::from_str::<Value>(cat.trim_start_matches('\u{feff}')).unwrap());
        for mode in ["DarkOS", "Windows"] {
            let f = Fake::new(&format!("three{mode}"));
            let mut reg = serde_json::Map::new();
            let changes: Vec<Value> = three.iter().map(|id| {
                let e = &cat.iter().find(|c| c["id"] == *id).unwrap()["apply"]["entries"][0];
                reg.insert(format!("LocalMachine\\{}::{}", crate::text(e, "path").trim_start_matches("HKLM:\\"), crate::text(e, "name")), json!({ "value": e["value"], "type": "DWord" }));
                json!({ "id": id, "status": "applied", "lastResult": { "source": "provisioning" }, "originalState": { "entries": [{ "path": e["path"], "name": e["name"], "type": "DWord", "existed": false, "value": null }] } })
            }).collect();
            f.put("dryrun-state.json", &json!({ "registry": reg, "services": {}, "tasks": {}, "appx": {}, "appxProvisioned": {}, "powerActive": "", "powerSchemes": [], "files": {}, "hiveLoaded": {} }));
            f.put("Recovery/manifest.json", &json!({ "darkosVersion": "1.0.0", "activeProfile": "none", "changes": changes, "snapshots": [], "history": [] }));
            let seen = || {
                let (c, m, s) = (f.on("Get-DarkOSCatalog", json!({}), mode).unwrap(), f.on("Get-DarkOSManifest", json!({}), mode).unwrap(), f.on("Get-DarkOSStatus", json!({}), mode).unwrap());
                rows(&c, &m, &s).into_iter().filter(|r| three.contains(&r.id.as_str())).collect::<Vec<_>>()
            };
            let r = seen();
            assert!(r.len() == 3 && r.iter().all(|r| r.in_use() && r.reversible && r.profiles.is_empty()), "{mode}: {r:?}");
            // the update and a profile leave them alone
            if mode == "DarkOS" {
                let p = f.1.with_file_name("update").display().to_string();
                let u = f.ask("Get-DarkOSUpdate", json!({ "Package": p })).unwrap();
                assert!(u["available"] == true && three.iter().all(|t| !u["undo"].to_string().contains(t)), "{u}");
            }
            let p = f.on("Set-DarkOSProfile", json!({ "Profile": "competitive" }), mode).unwrap();
            assert!(three.iter().all(|t| !p["results"].to_string().contains(t)), "{mode}");
            assert_eq!(seen().iter().filter(|r| r.in_use()).count(), 3, "{mode}");
            assert_eq!(summary(&f.on("Invoke-DarkOSChange", json!({ "Id": three, "Action": "Revert" }), mode).unwrap()).ok, 3, "{mode}");
            assert!(seen().iter().all(|r| !r.on()), "{mode}");
            let left = f.on("Get-DarkOSCatalog", json!({}), "Windows").unwrap().to_string();
            assert!(three.iter().all(|t| !left.contains(&format!("\"{t}\""))), "not offered again on Windows");
        }
    }
    /// An installed DarkOS 1.1.0 has the catalogue of its day and no update to get another one: a profile would bring back what left it.
    #[test]
    fn the_catalogue_that_counts() {
        let d = std::env::temp_dir().join(format!("dh-dk-cat-{}", std::process::id()));
        std::fs::create_dir_all(d.join(r"Recovery\policy")).unwrap();
        let ours = |on| catalog(on, &d).is_some();
        assert!(ours(true) && ours(false), "it lost its own");
        std::fs::write(d.join(r"Recovery\policy\catalog.json"), "[]").unwrap();
        assert!(!ours(true) && ours(false), "no record: nobody knows");
        let now = serde_json::from_str::<Value>(&std::fs::read_to_string(sys::bundled("electron/services/darkos/update/update.json").unwrap()).unwrap()).unwrap();
        for (v, is) in [("1.0.0", false), (crate::text(&now, "version"), true), ("99.0.0", false)] {
            std::fs::write(d.join(r"Recovery\manifest.json"), format!("\u{feff}{{\"darkosVersion\":\"{v}\"}}")).unwrap();
            assert_eq!(ours(true), is, "{v}");
        }
        std::fs::remove_dir_all(d).unwrap();
    }
    /// The image of DarkOS throws away the copies of what the Store gives back: 20 of the 25 apps of a real one were not in the list.
    #[test]
    fn an_app_without_a_copy_is_still_a_removed_app() {
        let f = Fake::new("apps");
        let gone = |id: &str, was: bool| json!({ "id": id, "status": "applied", "originalState": { "wasProvisioned": was, "installed": [] } });
        let cat = std::fs::read_to_string(f.1.with_file_name("policy").join("catalog.json")).unwrap();
        let cat = crate::list(&serde_json::from_str::<Value>(cat.trim_start_matches('\u{feff}')).unwrap());
        let store: Vec<&Value> = cat.iter().filter(|c| c["component"] == "appx" && c["apply"]["storeId"].is_string()).collect();
        let id = |n: usize| crate::text(store[n], "id");
        f.put("Recovery/manifest.json", &json!({ "darkosVersion": "1.1.0", "activeProfile": "none", "changes": [gone(id(0), true), gone(id(1), false)], "snapshots": [], "history": [] }));
        let a = apps(&f.ask("Get-DarkOSRemovedApps", json!({})).unwrap());
        assert_eq!(a.len(), 1, "the other one was never on this PC: {a:?}");
        assert!(a[0].store && a[0].restorable && !a[0].installed && a[0].name == store[0]["apply"]["packageName"]);
        let r = f.ask("Restore-DarkOSAppx", json!({ "PackageName": [a[0].name] })).unwrap();
        assert_eq!(summary(&r).ok, 1);
        assert!(apps(&f.ask("Get-DarkOSRemovedApps", json!({})).unwrap())[0].installed);
    }
    /// What waits for a restart is in use too: another profile and an older point undo it, and the profile of the point comes back.
    #[test]
    fn a_point_and_a_profile_see_what_waits_for_a_restart() {
        let f = Fake::new("wait");
        let wait = |id: &str| json!({ "id": id, "status": "pending-reboot", "originalState": { "startType": "Manual", "status": "Stopped" } });
        let id = "svc.lean.trkwks";
        f.put("Recovery/manifest.json", &json!({ "darkosVersion": "1.1.0", "activeProfile": "competitive", "changes": [wait(id)], "history": [], "snapshots": [{ "id": "p", "label": "p", "ts": "", "path": "p.json" }] }));
        f.put("Recovery/p.json", &json!({ "id": "p", "activeProfile": "none", "changes": [] }));
        f.put("dryrun-state.json", &json!({ "registry": {}, "tasks": {}, "appx": {}, "appxProvisioned": {}, "powerActive": "", "powerSchemes": [], "files": {}, "hiveLoaded": {}, "services": { "TrkWks": { "startType": "Automatic", "status": "Running" } } }));
        let boot = |f: &Fake| f.ask("Get-DarkOSRebootPending", json!({})).unwrap()["rebootPending"] == true;
        assert!(boot(&f));
        assert_eq!(summary(&f.ask("Restore-DarkOSSnapshot", json!({ "Id": "p" })).unwrap()).ok, 1);
        let m = f.ask("Get-DarkOSManifest", json!({})).unwrap();
        assert_eq!((crate::text(&m, "activeProfile"), crate::text(&m["changes"][0], "status")), ("none", "reverted"));
        // after the restart Windows has it as asked: nothing waits any more
        f.put("Recovery/manifest.json", &json!({ "darkosVersion": "1.1.0", "activeProfile": "none", "changes": [wait(id)], "history": [], "snapshots": [] }));
        f.put("dryrun-state.json", &json!({ "registry": {}, "tasks": {}, "appx": {}, "appxProvisioned": {}, "powerActive": "", "powerSchemes": [], "files": {}, "hiveLoaded": {}, "services": { "TrkWks": { "startType": "Disabled", "status": "Stopped" } } }));
        assert!(!boot(&f));
        let live = f.ask("Get-DarkOSStatus", json!({ "Id": [id] })).unwrap();
        let r = rows(&json!([{ "id": id }]), &json!({ "changes": [wait(id)] }), &live);
        assert_eq!((r[0].status.as_str(), r[0].live), ("applied", Some(true)));
    }
    /// The first visit asks six things at once, and each made the record: some of them failed on the file of another.
    #[test]
    fn six_questions_at_once_on_the_first_visit() {
        let f = Fake::new("race");
        let bad: Vec<_> = std::thread::scope(|s| {
            let l: Vec<_> = ["Get-DarkOSManifest", "Get-DarkOSStatus", "Get-DarkOSRemovedApps", "Get-DarkOSSnapshot", "Get-DarkOSFailures", "Get-DarkOSRebootPending"].map(|c| s.spawn(|| f.ask(c, json!({})))).into_iter().collect();
            l.into_iter().filter_map(|h| h.join().unwrap().err()).collect()
        });
        assert!(bad.is_empty(), "{bad:?}");
    }
    /// The first logon takes out of a laptop what is not for it; a profile brought it back.
    #[test]
    fn a_profile_leaves_out_what_does_not_fit_the_pc() {
        for (battery, cpu, left) in [(true, "Ryzen 7 5700", vec!["power.ultimate.active", "power.hibernate.off"]), (false, "AMD Ryzen 9 9950X 16-Core Processor", vec!["power.ultimate.active"])] {
            let f = Fake::new(&format!("fit{battery}{}", cpu.len()));
            f.put("dryrun-state.json", &json!({ "registry": {}, "services": {}, "tasks": {}, "appx": {}, "appxProvisioned": {}, "powerActive": "", "powerSchemes": [], "files": {}, "hiveLoaded": {}, "hardware": { "battery": battery, "cpu": cpu, "ram": 16, "cores": 8 } }));
            f.put("Recovery/manifest.json", &json!({ "darkosVersion": "1.1.0", "activeProfile": "none", "changes": [{ "id": "ui.light", "status": "applied" }], "snapshots": [], "history": [] }));
            let r = f.ask("Set-DarkOSProfile", json!({ "Profile": "darkosDefault" })).unwrap();
            assert!(crate::list(&f.ask("Get-DarkOSManifest", json!({})).unwrap()["changes"]).iter().any(|c| c["id"] == "ui.light" && c["status"] == "applied"), "of no profile: a choice of its own");
            let done: Vec<_> = crate::list(&r["results"]).iter().map(|x| crate::text(x, "id").to_string()).collect();
            assert!(done.len() > 50);
            // and the page does not go on asking for them
            let l = f.ask("Get-DarkOSStatus", json!({ "Id": left })).unwrap();
            let c = json!(left.iter().map(|id| json!({ "id": id, "profiles": ["darkosDefault"] })).collect::<Vec<_>>());
            assert!(diff(&rows(&c, &Value::Null, &l), "darkosDefault").0.is_empty());
            let on = json!({ "changes": [{ "id": left[0], "status": "applied" }] });
            assert_eq!(diff(&rows(&c, &on, &l), "darkosDefault").1.len(), 1, "the profile undoes it");
            for id in ["power.ultimate.active", "power.hibernate.off"] {
                assert_eq!(done.iter().any(|d| d == id), !left.contains(&id), "{cpu} {battery} {id}");
            }
        }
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
