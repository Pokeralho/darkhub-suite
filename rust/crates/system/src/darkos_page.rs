//! DarkOS Center. On DarkOS: see, undo and recover what it changed. On another Windows: the same changes, one by one. Where the
//! module that does this is missing: what DarkOS is, and what works without it.
use crate::darkos::{self, App, Env, Row, Summary};
use crate::media::{self, Drive, Release};
use crate::pieces::{self, Card, card, many};
use crate::{Msg, Task, power, winget};
use dh_core::activity;
use dh_core::i18n::{I18n, Lang};
use dh_core::nav::{self, plain};
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job, Metric};
use dh_core::work::{Out, Stream};
use dh_core::{Cx, eclipse, motion, sys, web};
use eframe::egui::{self, Align, Color32, Context, FontId, Layout, Pos2, Rect, RichText, Sense, Ui, UiBuilder, Vec2, pos2, vec2};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Default, Debug)]
enum Tab {
    #[default]
    Overview,
    Changes,
    Profiles,
    Recovery,
    Problems,
    Install,
    System,
}

const PROFILES: [&str; 3] = ["darkosDefault", "competitive", "maxPerformance"];
const CATEGORIES: [&str; 10] = ["gaming", "power", "network", "services", "privacy", "ui", "tasks", "appx", "debloat", "other"];
const EDGE_ITEMS: [&str; 6] = ["edge.noDesktopShortcut", "svc.lean.edgeupdate", "svc.lean.edgeupdatem", "svc.lean.microsoftedgeelevationservice", "task.edge.updatecore.disabled", "task.edge.updateua.disabled"];

/// What the module is asked, and for how many minutes it may say nothing.
const ASKS: [(&str, u64); 8] = [("Get-DarkOSCatalog", 2), ("Get-DarkOSManifest", 2), ("Get-DarkOSStatus", 5), ("Get-DarkOSRemovedApps", 2), ("Get-DarkOSSnapshot", 2), ("Get-DarkOSFailures", 2), ("Get-DarkOSRebootPending", 1), ("Get-DarkOSUpdate", 2)];
const CATALOG: usize = 0;
const RECORD: usize = 1;
const LIVE: usize = 2;
const APPS: usize = 3;
const SNAPS: usize = 4;
const FAILS: usize = 5;
const BOOT: usize = 6;
const UPDATE: usize = 7;

/// What takes an installed DarkOS to the newer version, and comes with DarkHub.
fn package() -> Option<PathBuf> {
    Some(sys::bundled("electron/services/darkos/update/update.json")?.parent()?.to_path_buf())
}
/// The wallpaper is still the one DarkOS came with.
fn our_wallpaper() -> bool {
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};
    let now: String = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Control Panel\Desktop").and_then(|k| k.get_value("WallPaper")).unwrap_or_default();
    now.is_empty() || now.to_lowercase().contains("darkos")
}

/// What this Windows says by itself, without the module.
#[derive(Default, Clone)]
struct Here {
    build: String,
    plan: String,
    active: Option<windows::core::GUID>,
    /// There is a power plan to go back to.
    old_plan: bool,
    /// Defender is in this Windows with its services off.
    shield_off: bool,
}
fn here() -> Here {
    let mut active = power::active();
    let plan = active.and_then(|g| power::name(&g)).unwrap_or_default();
    // Windows only has copies of this one, each with a number of its own
    if ["Ultimate Performance", "Desempenho Máximo"].contains(&plan.as_str()) || !plan.is_empty() && power::name(&power::ULTIMATE).as_ref() == Some(&plan) {
        active = Some(power::ULTIMATE);
    }
    Here { build: media::build().unwrap_or_default(), plan, active, old_plan: power::previous().is_some(), shield_off: dh_optimizer::defender::off() }
}

enum News {
    Here(Here),
    Env(Result<Env, String>),
    /// For the home page: nothing else was asked.
    Home(Env),
    Answer(usize, Result<Value, String>),
}

/// The catalogue and the record of an installed DarkOS are files: read here they show at once, and the module takes seconds.
fn file(env: &Env, n: usize) -> Option<Value> {
    let f = match n {
        CATALOG => r"Recovery\policy\catalog.json",
        RECORD => r"Recovery\manifest.json",
        _ => return None,
    };
    let v: Value = serde_json::from_str(std::fs::read_to_string(env.root.join(f)).ok()?.trim_start_matches('\u{feff}')).ok()?;
    (env.darkos && (v.is_array() || v["changes"].is_array())).then_some(v)
}

/// The answers of a DarkOS that is not this PC (`nav::pretend`), to draw what needs an administrator or another state to be seen.
fn pretend(how: &str, out: &Out<News>) {
    let Some(cat) = package().and_then(|p| std::fs::read_to_string(p.with_file_name("policy").join("catalog.json")).ok()).and_then(|s| serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok()) else { return };
    let l = crate::list(if cat.is_array() { &cat } else { &cat["changes"] });
    let mine = |c: &Value| crate::list(&c["profiles"]).contains(&json!("competitive"));
    let changes: Vec<_> = l.iter().filter(|c| mine(c)).map(|c| json!({ "id": c["id"], "status": "applied" })).collect();
    let mut left = if how == "lost" { 3u8 } else { 0 };
    let live: Vec<_> = l.iter().map(|c| {
        let gone = left > 0 && mine(c) && c["component"] == "service";
        left -= u8::from(gone);
        let account = (c["scope"] == "defaultUser").then_some(mine(c));
        json!({ "id": c["id"], "live": mine(c) && !gone, "present": true, "account": account })
    }).collect();
    let version = if how == "update" { "1.0.0" } else { "1.1.0" };
    let point = |id: &str, name: &str| json!({ "id": id, "label": name, "ts": "2026-12-30T21:10:00Z" });
    let apps: Vec<_> = l.iter().filter(|c| mine(c) && c["component"] == "appx").map(|c| json!({ "packageName": c["apply"]["packageName"], "restorable": true, "currentlyInstalled": false, "preserved": false })).collect();
    let folder = PathBuf::from(r"C:\pretend");
    let env = Env { darkos: true, cli: folder.join(r"bin\DarkOS.Cli.ps1"), root: folder, version: 14 };
    out.send(News::Here(Here { build: "26300.9457".into(), plan: "Ultimate Performance".into(), active: Some(power::ULTIMATE), ..Default::default() }));
    out.send(News::Env(Ok(env)));
    for (n, v) in [
        (CATALOG, cat.clone()),
        (RECORD, json!({ "darkosVersion": version, "activeProfile": "competitive", "changes": changes })),
        (LIVE, json!(live)),
        (APPS, json!(apps)),
        (SNAPS, json!([point("1", "Antes do DarkOS 1.1.0"), point("2", "Tudo certo")])),
        (FAILS, json!([])),
        (BOOT, json!({ "rebootPending": false })),
        (UPDATE, json!({ "available": how == "update", "from": version, "to": "1.1.0" })),
    ] {
        out.send(News::Answer(n, Ok(v)));
    }
}

/// For the card of the home page, once: the files, and one question to the module (what is really in effect).
fn glance(out: &Out<News>) {
    if let Some(how) = nav::pretend() {
        return pretend(how, out);
    }
    let Ok(env) = darkos::env() else { return };
    for n in [CATALOG, RECORD] {
        match file(&env, n) {
            Some(v) => _ = out.send(News::Answer(n, Ok(v))),
            None => return, // a damaged one: the page reads it through the module and says what is wrong
        }
    }
    out.send(News::Home(env.clone()));
    out.send(News::Answer(LIVE, darkos::call(&env, ASKS[LIVE].0, &json!({}), ASKS[LIVE].1, |_, _| {})));
}
/// The version of the package that comes with DarkHub, when it is newer than the one of this record.
fn newer(record: &Value) -> Option<String> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(package()?.join("update.json")).ok()?).ok()?;
    let (now, new) = (crate::text(record, "darkosVersion"), crate::text(&v, "version"));
    (!now.is_empty() && older(now, new)).then(|| new.to_string())
}
fn older(a: &str, b: &str) -> bool {
    let n = |s: &str| s.split('.').map(|x| x.parse::<u32>().ok()).collect::<Option<Vec<_>>>();
    matches!((n(a), n(b)), (Some(a), Some(b)) if a < b)
}

/// The invitation of the home page on another Windows.
#[derive(serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
struct Invite {
    closed: bool,
}
const INVITE: &str = "darkos-invite";
const SITE: &str = "https://darkos.darkhub.ink/";

/// Each answer is sent when it comes: the slowest one takes minutes on a cold PC, and the others do not wait for it.
fn read(out: &Out<News>) {
    if let Some(how) = nav::pretend().filter(|h| *h != "invite") {
        return pretend(how, out);
    }
    out.send(News::Here(here()));
    let env = darkos::env();
    out.send(News::Env(env.clone()));
    let Ok(env) = &env else { return };
    let mut left = Vec::new();
    for n in [APPS, FAILS, SNAPS, BOOT, LIVE, UPDATE, RECORD, CATALOG] {
        match (file(env, n), n == UPDATE && !(env.darkos && package().is_some())) {
            (Some(v), _) => _ = out.send(News::Answer(n, Ok(v))),
            (_, true) => _ = out.send(News::Answer(n, Ok(Value::Null))),
            _ => left.push(n), // the last one goes first
        }
    }
    // each one is a PowerShell of its own: eight at a time stop a PC with two cores
    let hands = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(2, ASKS.len());
    let left = std::sync::Mutex::new(left);
    std::thread::scope(|s| for _ in 0..hands {
        s.spawn(|| loop {
            let next = left.lock().unwrap().pop();
            let Some(n) = next else { break };
            let args = package().filter(|_| n == UPDATE).map_or(json!({}), |p| json!({ "Package": p }));
            out.send(News::Answer(n, darkos::call(env, ASKS[n].0, &args, ASKS[n].1, |_, _| {})));
        });
    });
}

/// All that is known. An answer that is asked for again stays until the new one comes.
#[derive(Default)]
struct State {
    here: Here,
    env: Option<Result<Env, String>>,
    said: [Value; 8],
    errors: [Option<String>; 8],
    /// Asked and not answered yet.
    open: [bool; 8],
    english: bool,
    /// Without administrator: the module does not see everything.
    blind: bool,
    /// None until both the catalogue and the record answered.
    rows: Option<Vec<Row>>,
    apps: Vec<App>,
}
impl State {
    fn env(&self) -> Option<&Env> {
        self.env.as_ref()?.as_ref().ok()
    }
    fn hear(&mut self, n: News) {
        match n {
            News::Here(h) => self.here = h,
            News::Env(e) => {
                self.open = [e.is_ok(); 8];
                self.env = Some(e);
            }
            News::Home(e) => self.env = self.env.take().or(Some(Ok(e))),
            News::Answer(n, r) => {
                self.open[n] = false;
                self.errors[n] = r.map(|v| self.said[n] = v).err();
                match n {
                    APPS => self.apps = darkos::apps(&self.said[APPS]),
                    CATALOG | RECORD | LIVE => self.look(),
                    _ => {}
                }
            }
        }
    }
    fn look(&mut self) {
        // without the record, also when it could not be read, everything would look like not applied
        if self.said[CATALOG].is_null() || self.said[RECORD].is_null() {
            return;
        }
        let mut r = darkos::rows(&self.said[CATALOG], &self.said[RECORD], &self.said[LIVE]);
        // "[...]" marks what a newer change replaced: only worth showing while it is applied
        r.retain(|r| r.on() || !r.text.starts_with('['));
        if self.blind {
            darkos::doubt(&mut r);
        }
        darkos::translate(&mut r, self.english);
        self.rows = Some(r);
    }
    fn rows(&self) -> &[Row] {
        self.rows.as_deref().unwrap_or_default()
    }
    /// Why there are no rows.
    fn unread(&self) -> Option<&String> {
        self.errors[CATALOG].as_ref().or(self.errors[RECORD].as_ref())
    }
    /// A number of the overview and its line, once this answer came; until then nothing is said that nobody knows yet.
    fn tile(&self, t: &I18n, n: usize, value: usize, line: String) -> (String, String) {
        let failed = self.errors[n].is_some() || matches!(self.env, Some(Err(_)));
        match self.said[n].is_null() {
            false => (value.to_string(), line),
            true if failed => ("--".into(), t.tx("Não foi lido", "Could not be read").into()),
            true if self.open[n] || self.env.is_none() => ("...".into(), t.tx("Lendo", "Reading").into()),
            true => (value.to_string(), line),
        }
    }
    fn failures(&self) -> Vec<Value> {
        crate::list(&self.said[FAILS])
    }
    fn profile(&self) -> &str {
        crate::text(&self.said[RECORD], "activeProfile")
    }
    /// The version DarkHub can take this DarkOS to, when it is not there yet.
    fn update(&self) -> Option<&str> {
        let u = &self.said[UPDATE];
        (u["available"] == true).then(|| crate::text(u, "to")).filter(|v| !v.is_empty())
    }
    /// Applied by us, but the system says otherwise: an update or another program put it back. An app that is here again is no
    /// loss: the person installed it.
    fn lost(&self) -> Vec<String> {
        self.rows().iter().filter(|r| r.undone() && !r.security && r.category != "appx").map(|r| r.id.clone()).collect()
    }
}

/// What the confirmation will run.
#[derive(Clone)]
enum Act {
    Change(Vec<String>, bool),
    Profile(String),
    Original,
    Apps(Vec<String>),
    Snapshot(String),
    Edge,
    /// To the version of the package.
    Update(PathBuf),
    Usb(Drive, PathBuf),
}

struct Ask {
    title: String,
    text: String,
    button: String,
    /// Names of the changes that weaken Windows' protection: need the box ticked.
    risky: Vec<String>,
    accept: bool,
    act: Act,
}
impl Ask {
    fn new(title: &str, text: impl Into<String>, button: &str, act: Act) -> Self {
        Self { title: title.into(), text: text.into(), button: button.into(), risky: vec![], accept: false, act }
    }
}

enum Done {
    Changes(Result<Summary, String>),
    Text(Result<String, String>),
    Plan(Here, Result<String, String>),
    Hash(PathBuf, Result<bool, String>),
}
enum Pick {
    Iso(PathBuf),
    Zip(PathBuf),
}

#[derive(Default)]
pub struct Page {
    tab: Tab,
    /// Area whose changes are open.
    area: Option<&'static str>,
    state: State,
    asked: bool,
    /// Something changed: read again, with the old answer still on screen.
    stale: bool,
    job: Stream<News>,
    /// The card of the home page read what it shows.
    glanced: bool,
    glance: Stream<News>,
    /// The version that the card offers.
    newer: Option<String>,
    invite: Option<Invite>,
    work: Task<Done>,
    ask: Option<Ask>,
    pick: ui::Ask<Pick>,
    search: String,
    preview: &'static str,
    snap_name: String,
    release: Option<Result<Release, String>>,
    release_job: Job<Result<Release, String>>,
    download: Task<Result<PathBuf, String>>,
    drives: Option<Result<Vec<Drive>, String>>,
    drives_job: Job<(Result<Vec<Drive>, String>, Vec<PathBuf>)>,
    isos: Vec<PathBuf>,
    iso: Option<PathBuf>,
    official: Option<(PathBuf, bool)>,
    drive: Option<Drive>,
    erase: bool,
    /// `work` is writing the USB drive.
    writing: bool,
    tamper: bool,
    msg: Msg,
}

fn profile_name(t: &I18n, darkos: bool, id: &str) -> String {
    if matches!(id, "" | "none") {
        return t.t("darkos.profile.none").into();
    }
    let k = if darkos { format!("darkos.profile.{id}") } else { format!("darkos.win.profile.{id}") };
    let n = t.t(&k);
    if n == k { id.into() } else { n.into() }
}

pub fn change(env: &Env, ids: &[String], apply: bool, security: bool, l: &crate::Live) -> Result<Value, String> {
    if ids.is_empty() || ids.len() > 500 || ids.iter().any(|i| i.len() > 160 || !i.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))) {
        return Err("invalid id".into());
    }
    darkos::call(env, "Invoke-DarkOSChange", &json!({ "Id": ids, "Action": if apply { "Apply" } else { "Revert" }, "Source": "darkhub", "ConfirmSecurity": security }), 15, |f, m| {
        l.part(Some(f));
        l.line(m);
    })
}

const DEFENDER: &str = "sec.defender.realtimeOff";

/// The module only puts back the values it changed itself. Where the image already came with Defender switched off that brings
/// nothing back, so the undo ends with the same `restore` as the home page and the optimizer.
fn with_defender(mut v: Value, r: Result<bool, String>) -> Summary {
    for k in ["results", "changes", "items"] {
        match v.get_mut(k) {
            Some(Value::Array(l)) => l.retain(|i| i["id"] != DEFENDER),
            Some(one) if one["id"] == DEFENDER => *one = Value::Null,
            _ => {}
        }
    }
    let mut s = if v["id"] == DEFENDER { Summary::default() } else { darkos::summary(&v) };
    match r {
        Ok(true) => s.pending += 1, // it starts with Windows
        Ok(false) => s.ok += 1,
        Err(e) => s.failed.push((DEFENDER.into(), e)),
    }
    s
}

/// Undoes the DarkOS blocks, installs Edge, and only says yes when msedge.exe is there.
/// `known`: id and words of each change of the module.
fn edge(env: &Env, known: &[(String, String)], lang: Lang, l: &crate::Live) -> Result<String, String> {
    use winreg::{RegKey, enums::*};
    let ids: Vec<String> = EDGE_ITEMS.iter().filter(|i| known.iter().any(|k| k.0 == **i)).map(|s| s.to_string()).collect();
    if !ids.is_empty() {
        let s = darkos::summary(&change(env, &ids, false, false, l)?);
        if !s.failed.is_empty() {
            return Err(s.failed.iter().map(|f| format!("{}: {}", known.iter().find(|k| k.0 == f.0).map_or(&f.0, |k| &k.1), f.1)).collect::<Vec<_>>().join("; "));
        }
    }
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let drop = |key: &str, value: &str| match hklm.open_subkey_with_flags(key, KEY_SET_VALUE | KEY_WOW64_64KEY).and_then(|k| k.delete_value(value)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    };
    drop(r"SOFTWARE\Microsoft\EdgeUpdateDev", "AllowUninstall")?;
    let o = winget::install("Microsoft.Edge", &l.stop, &mut |s| l.line(s));
    let t = I18n::new(lang);
    let exe = ["ProgramFiles(x86)", "ProgramFiles"].iter().filter_map(std::env::var_os).map(|p| PathBuf::from(p).join(r"Microsoft\Edge\Application\msedge.exe")).find(|p| p.is_file());
    match exe {
        Some(p) => {
            drop(r"SOFTWARE\DarkOS", "EdgeRemoved")?;
            Ok(format!("{} {}", t.tx("O Microsoft Edge está instalado:", "Microsoft Edge is installed:"), p.display()))
        }
        None => Err(crate::setup_page::result_text(&t, &o).0),
    }
}

fn steps(t: &I18n) -> Vec<(&'static str, String)> {
    ["prepare", "mount", "copy", "split", "verify"].iter().map(|s| (*s, t.t(&format!("darkos.usb.step.{s}")).to_string())).collect()
}

/// The file only gets its final name once all of it matched its SHA-256.
fn fetch(r: &Release, l: &crate::Live) -> Result<PathBuf, String> {
    let to = media::downloads().join(&r.iso);
    if to.is_file() && web::sha256_file(&to).map_err(|e| e.to_string())? == r.sha256 {
        return Ok(to);
    }
    let mut shown = -1;
    web::download_long(&r.url, &to, &r.sha256, 12 << 30, &l.stop, |n, all| {
        let f = all.filter(|a| *a > 0).map(|a| n as f32 / a as f32);
        let pct = f.map_or(0, |f| (f * 100.0) as i32);
        if pct != shown {
            shown = pct;
            l.part(f);
        }
    })?;
    Ok(to)
}

fn category(r: &Row) -> &'static str {
    CATEGORIES.into_iter().find(|c| *c == r.category).unwrap_or("other")
}
fn area_look(c: &str) -> (&'static str, Color32) {
    match c {
        "gaming" => ("Gamepad2", P.lime),
        "power" => ("Zap", P.peach),
        "network" => ("Globe", P.sky),
        "services" => ("Settings2", P.teal),
        "privacy" => ("EyeOff", P.rose),
        "ui" => ("AppWindow", P.sky),
        "tasks" => ("Calendar", P.teal),
        "appx" => ("Package", P.peach),
        "debloat" => ("Eraser", P.lime),
        _ => ("Layers", P.rose),
    }
}
fn profile_icon(p: &str) -> (&'static str, Color32) {
    match p { "competitive" => ("Target", P.peach), "maxPerformance" => ("Rocket", P.rose), _ => ("Layers", P.teal) }
}
/// Word and colour for the state of a change.
fn status(r: &Row) -> (&str, Color32) {
    if r.absent && !r.on() {
        ("absent", P.faint)
    } else if r.on() {
        (&r.status, if r.status == "applied" { P.ok } else { P.warn })
    } else if r.mine.or(r.live) == Some(true) {
        ("live", P.ok)
    } else {
        (&r.status, if r.status == "failed" { P.bad } else { P.muted })
    }
}

impl Page {
    /// Can something be changed now?
    fn ready(&self) -> bool {
        !self.work.running() && self.state.rows.is_some() && !self.state.open[CATALOG] && !self.state.open[RECORD]
    }

    fn ask_change(&mut self, t: &I18n, ids: Vec<String>, apply: bool) {
        let of: Vec<&Row> = self.state.rows().iter().filter(|r| ids.contains(&r.id)).collect();
        let risky: Vec<String> = of.iter().filter(|r| r.security && apply).map(|r| r.text.clone()).collect();
        let mut text = if of.len() <= 14 {
            of.iter().map(|r| r.text.clone()).collect::<Vec<_>>().join("\n")
        } else {
            CATEGORIES.iter().map(|c| (c, of.iter().filter(|r| category(r) == *c).count())).filter(|x| x.1 > 0).map(|(c, n)| format!("{}: {n}", t.t(&format!("darkos.cat.{c}")))).collect::<Vec<_>>().join("\n")
        };
        let apps = of.iter().filter(|r| r.category == "appx").count();
        if apply && apps > 0 {
            text += &format!("\n\n{}", t.tx("{n} aplicativos do Windows serão removidos. Dá para trazê-los de volta em Recuperação.", "{n} Windows apps will be removed. You can bring them back in Recovery.").replace("{n}", &apps.to_string()));
        }
        if of.iter().any(|r| r.reboot) {
            text += &format!("\n\n{}", t.tx("Parte disso só vale depois de reiniciar.", "Some of this only takes effect after a restart."));
        } else if of.iter().any(|r| r.fresh) {
            text += &format!("\n\n{}", t.tx("Parte disso aparece quando você sair da sua conta do Windows e entrar de novo.", "Some of this shows after you sign out of Windows and in again."));
        }
        let button = if apply { t.tx("Aplicar", "Apply") } else { t.t("darkos.change.undo") };
        self.ask = Some(Ask { risky, ..Ask::new(&format!("{button} ({})", of.len()), text, button, Act::Change(ids, apply)) });
    }

    fn ask_update(&mut self, t: &I18n, to: &str) {
        let Some(p) = package() else { return };
        let u = &self.state.said[UPDATE];
        let n = |k: &str| crate::list(&u[k]).len();
        let text = [
            t.tx("Um ponto de retorno é criado antes, em Recuperação. O que você mesmo ligou no DarkHub não muda.", "A point to go back to is made first, in Recovery. What you switched on yourself in DarkHub does not change.").to_string(),
            t.tx("{a} ajustes que quebravam coisas voltam ao padrão do Windows: impressora, conta do Xbox nos jogos, rede local, diagnóstico e outros. {b} ajustes novos entram.", "{a} changes that broke things go back to the Windows default: printing, the Xbox account in games, local network, diagnostics and others. {b} new changes come in.").replace("{a}", &n("undo").to_string()).replace("{b}", &n("add").to_string()),
            t.tx("O Windows Update volta a baixar drivers e atualizações. Reinicie no fim e abra Drivers para instalar o da placa de vídeo.", "Windows Update downloads drivers and updates again. Restart at the end and open Drivers to install the one for the graphics card.").to_string(),
        ].join("\n\n");
        let title = format!("{} {to}", t.tx("Atualizar para o DarkOS", "Update to DarkOS"));
        self.ask = Some(Ask { accept: our_wallpaper(), ..Ask::new(&title, text, t.tx("Atualizar", "Update"), Act::Update(p)) });
    }

    /// `security`: the box of the question was ticked.
    fn run(&mut self, ctx: &Context, t: &I18n, act: Act, security: bool) {
        self.msg = None;
        self.tamper = false;
        self.writing = matches!(act, Act::Usb(..));
        let known: Vec<(String, String)> = self.state.rows().iter().map(|r| (r.id.clone(), r.text.clone())).collect();
        let defender = self.state.rows().iter().any(|r| r.id == DEFENDER && r.on());
        let (lang, wrote) = (t.lang, t.tx("Pronto: o pendrive {d} tem o instalador do DarkOS.", "Done: the USB drive {d} has the DarkOS installer.").to_string());
        let steps = steps(t);
        let env = self.state.env().cloned();
        self.work.start(ctx, move |l| {
            let say = |f: f32, m: &str| {
                l.part(Some(f));
                l.line(m);
            };
            // writing the drive is the only one that works without the module
            let env = match (env, act) {
                (_, Act::Usb(d, iso)) => return Done::Text(media::write(&d, &iso, |s, f| {
                    if let Some(x) = steps.iter().find(|x| x.0 == s) {
                        l.line(x.1.clone());
                    }
                    l.part(f);
                }).map(|d| wrote.replace("{d}", &d))),
                (Some(env), act) => (env, act),
                (None, _) => return Done::Text(Err("no-module".into())),
            };
            let (env, act) = env;
            let call = |c, a: Value| Done::Changes(darkos::call(&env, c, &a, 30, say).map(|v| darkos::summary(&v)));
            match act {
                Act::Change(ids, apply) => Done::Changes(change(&env, &ids, apply, security, l).map(|v| {
                    if !apply && ids.iter().any(|i| i == DEFENDER) { with_defender(v, dh_optimizer::defender::restore()) } else { darkos::summary(&v) }
                })),
                Act::Profile(p) => call("Set-DarkOSProfile", json!({ "Profile": p, "ConfirmSecurity": security })),
                // "everything" has Defender in it too
                Act::Original if defender => Done::Changes(darkos::call(&env, "Restore-DarkOSProfile", &json!({}), 30, say).map(|v| with_defender(v, dh_optimizer::defender::restore()))),
                Act::Original => call("Restore-DarkOSProfile", json!({})),
                Act::Apps(a) => call("Restore-DarkOSAppx", json!({ "PackageName": a })),
                Act::Snapshot(id) => call("Restore-DarkOSSnapshot", json!({ "Id": id })),
                Act::Update(p) => call("Update-DarkOS", json!({ "Package": p, "Theme": security })),
                Act::Edge => Done::Text(edge(&env, &known, lang, l)),
                Act::Usb(..) => unreachable!("written above"),
            }
        });
    }

    fn go(&mut self, ui: &Ui, to: Tab) {
        (self.tab, self.area) = (to, None);
        pieces::to_top(ui);
    }

    // ---- without the module

    /// What DarkOS is, and what DarkHub does on this Windows without it.
    fn plain(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let mut to = None;
        stage(ui, None, "", t.tx("O Windows 11 Pro, leve e pronto para jogar", "Windows 11 Pro, light and ready to play"), t.tx("O DarkOS já vem ajustado e sem o que pesa, e tudo o que saiu pode voltar.", "DarkOS comes tuned and without the dead weight, and all that was taken out can come back."), |ui| {
            if ui::go(ui, "Disc", t.tx("Instalar o DarkOS", "Install DarkOS"), true).clicked() {
                to = Some(Tab::Install);
            }
        });
        ui.add_space(10.0);
        ui::section(ui, t.tx("Funciona neste Windows, do jeito que ele está", "Works on this Windows, just as it is"));
        let plan = if self.state.here.plan.is_empty() { t.tx("Mais desempenho ou mais bateria", "More speed or more battery").to_string() } else { format!("{} {}", t.tx("Agora:", "Now:"), self.state.here.plan) };
        let l: [(&str, Color32, &str, &str); 6] = [
            ("Zap", P.lime, "optimizer", t.tx("Os ajustes de desempenho e privacidade, com volta", "The speed and privacy changes, with a way back")),
            ("Eraser", P.sky, "cleaner", t.tx("Tira os arquivos que sobram", "Takes out the files left over")),
            ("Package", P.peach, "setuphub", t.tx("Seus programas de volta, de uma vez", "Your programs back, in one go")),
            ("Cpu", P.teal, "driver", t.tx("Placa de vídeo, chipset e o resto em dia", "Graphics, chipset and the rest up to date")),
            ("Battery", P.rose, "", &plan),
            ("ShieldCheck", P.sky, "security", t.tx("O que protege este PC e o que falta", "What protects this PC and what is missing")),
        ];
        ui::grid(ui, 270.0, l.len(), |ui, n| {
            let (icon, tint, id, line) = l[n];
            let name = if id.is_empty() { t.t("darkos.sys.hw.power") } else { nav::name(t, id) };
            if card(ui, Card { tall: 116.0, ..Card::new(icon, tint, name, line) }).clicked() {
                if id.is_empty() { to = Some(Tab::System) } else { *cx.go = Some(id) }
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui::icon(ui, "Info", 15.0, P.muted);
            ui.label(RichText::new(t.tx("Os ajustes do DarkOS, um a um, aparecem aqui com o módulo dele, que não veio nesta instalação do DarkHub. Instalar o DarkHub de novo traz o módulo.", "The DarkOS changes, one by one, show up here with its module, which did not come with this installation of DarkHub. Installing DarkHub again brings it.")).size(12.5).color(P.muted));
        });
        if let Some(to) = to {
            self.go(ui, to);
        }
    }

    // ---- with it

    fn overview(&mut self, ui: &mut Ui, t: &I18n) {
        let (mut to, mut area) = (None, None);
        if self.release.is_none() && !self.release_job.running() && self.state.env().is_some_and(|e| e.darkos) {
            self.release_job.start(ui.ctx(), media::latest); // to say that there is a newer DarkOS
        }
        if let Some(v) = self.state.update().map(String::from) && pieces::alert(ui, "Sparkles", P.corona, &format!("{} {v}", t.tx("Atualização para o DarkOS", "Update to DarkOS")), t.tx("Conserta drivers do Windows Update, impressora, Xbox e rede", "Fixes Windows Update drivers, printing, Xbox and network"), "Download", t.tx("Atualizar", "Update")) && self.ready() {
            self.ask_update(t, &v);
        }
        let lost = self.state.lost();
        if !lost.is_empty() && pieces::alert(ui, "Undo2", P.warn, &many(lost.len(), t.tx("1 ajuste não está mais valendo", "1 change is no longer in effect"), t.tx("{n} ajustes não estão mais valendo", "{n} changes are no longer in effect")), t.tx("Uma atualização do Windows ou outro programa trocou o valor", "A Windows update or another program changed the value"), "Check", t.t("darkos.change.reapply")) && self.ready() {
            self.ask_change(t, lost, true);
        }
        let s = &self.state;
        let on_darkos = s.env().is_some_and(|e| e.darkos);
        let (total, on) = (s.rows().iter().filter(|r| !r.absent || r.on()).count(), s.rows().iter().filter(|r| r.in_use()).count());
        if s.rows.is_none() {
            ui::skeleton(ui, Vec2::new(ui.available_width(), 204.0));
        } else {
            let custom = on > 0 && !PROFILES.contains(&s.profile());
            let profile = if custom { t.tx("Personalizado", "Custom").into() } else { profile_name(t, on_darkos, s.profile()) };
            let share = on as f32 / total.max(1) as f32;
            let words = format!("{}%", (share * 100.0).round());
            let version = crate::text(&s.said[RECORD], "darkosVersion");
            let title = if on_darkos { format!("DarkOS {version}").trim().to_string() } else { t.tx("Os ajustes do DarkOS, no seu Windows", "The DarkOS changes, on your Windows").into() };
            let line = if on == 0 {
                t.tx("Cada ajuste guarda o valor de antes e pode ser desfeito. Comece por um perfil ou escolha por área.", "Each change keeps the value from before and can be undone. Start with a profile or choose by area.").to_string()
            } else {
                format!("{}: {profile}. {}", t.t("darkos.ov.profile"), t.tx("{a} de {b} ajustes em uso.", "{a} of {b} changes in use.").replace("{a}", &on.to_string()).replace("{b}", &total.to_string()))
            };
            stage(ui, Some((share, &words)), t.tx("em uso", "in use"), &title, &line, |ui| {
                if ui::go(ui, "Layers", t.tx("Escolher um perfil", "Choose a profile"), true).clicked() {
                    to = Some(Tab::Profiles);
                }
            });
        }
        ui.add_space(4.0);
        let fails = s.failures().len();
        let news = self.release.as_ref().and_then(|r| r.as_ref().ok()).filter(|r| on_darkos && media::newer(&r.build, &s.here.build)).is_some();
        let gone = s.apps.iter().filter(|a| !a.installed).count();
        let saved = if gone == 0 { t.tx("Nenhum saiu daqui", "None left").into() } else { many(s.apps.iter().filter(|a| a.restorable && !a.installed).count(), t.tx("1 pode voltar", "1 can come back"), t.tx("{n} podem voltar", "{n} can come back")) };
        let snaps = crate::list(&s.said[SNAPS]).len();
        let (n_snaps, l_snaps) = s.tile(t, SNAPS, snaps, t.tx("Pontos para voltar", "Points to go back to").into());
        let (n_apps, l_apps) = s.tile(t, APPS, gone, saved);
        let (n_fails, l_fails) = s.tile(t, FAILS, fails, if fails > 0 { t.tx("Veja o motivo", "See the reason") } else { t.tx("Tudo certo", "All good") }.into());
        let l = [
            (Metric { icon: "Monitor", tint: P.sky, label: t.t("darkos.ov.build"), value: if s.here.build.is_empty() { "--" } else { &s.here.build }, detail: if news { t.tx("Há uma mais nova", "There is a newer one") } else { t.tx("A deste PC", "The one on this PC") }, level: None, alarm: false, link: true }, Tab::Install),
            (Metric { icon: "Camera", tint: P.teal, label: t.t("darkos.ov.snapshots"), value: &n_snaps, detail: &l_snaps, level: None, alarm: false, link: true }, Tab::Recovery),
            (Metric { icon: "Package", tint: P.peach, label: t.t("darkos.ov.removedApps"), value: &n_apps, detail: &l_apps, level: None, alarm: false, link: true }, Tab::Recovery),
            (Metric { icon: "AlertTriangle", tint: if fails > 0 { P.bad } else { P.lime }, label: t.t("darkos.ov.failed"), value: &n_fails, detail: &l_fails, level: None, alarm: false, link: true }, Tab::Problems),
        ];
        let mut l = l.map(Some);
        ui::grid(ui, 180.0, 4, |ui, n| if let Some((m, tab)) = l[n].take() && ui::metric(ui, m).clicked() {
            to = Some(tab);
        });
        ui.add_space(8.0);
        ui::section(ui, if on > 0 { t.tx("O que mudou, por área", "What changed, by area") } else { t.tx("Os ajustes, por área", "The changes, by area") });
        if self.areas(ui, t, &mut area) {
            self.stale = true;
        }
        ui.add_space(6.0);
        ui::fold(t.tx("Detalhes técnicos", "Technical details")).show(ui, |ui| if let Some(e) = self.state.env() {
            ui::facts(ui, "dk-tech", &[
                (t.t("darkos.ov.module").into(), format!("v{}  {}", e.version, e.cli.display())),
                (t.t("darkos.ov.root").into(), e.root.display().to_string()),
            ]);
        });
        if let Some(a) = area {
            self.go(ui, Tab::Changes);
            self.area = Some(a);
        } else if let Some(to) = to {
            self.go(ui, to);
        }
    }

    /// One card per area. True: read again.
    fn areas(&self, ui: &mut Ui, t: &I18n, open: &mut Option<&'static str>) -> bool {
        if self.state.rows.is_none() {
            let e = self.state.unread().map(|e| crate::explain(t, e));
            return ui::waiting(ui, t, e.as_deref(), 4, 60.0);
        }
        let l: Vec<(&'static str, usize, usize)> = CATEGORIES.into_iter().filter_map(|c| {
            let l: Vec<&Row> = self.state.rows().iter().filter(|r| category(r) == c).collect();
            (!l.is_empty()).then(|| (c, l.iter().filter(|r| r.in_use()).count(), l.len()))
        }).collect();
        ui::grid(ui, 230.0, l.len(), |ui, n| {
            let (c, on, all) = l[n];
            let (icon, tint) = area_look(c);
            let line = if on == 0 { many(all, t.tx("1 ajuste, nenhum em uso", "1 change, not in use"), t.tx("{n} ajustes, nenhum em uso", "{n} changes, none in use")) } else { t.tx("{a} de {b} em uso", "{a} of {b} in use").replace("{a}", &on.to_string()).replace("{b}", &all.to_string()) };
            if card(ui, Card { share: (on > 0).then_some(on as f32 / all as f32), ..Card::new(icon, tint, t.t(&format!("darkos.cat.{c}")), &line) }).clicked() {
                *open = Some(c);
            }
        });
        false
    }

    fn changes(&mut self, ui: &mut Ui, t: &I18n) {
        let mut ask = None;
        let ready = self.ready();
        if let Some(c) = self.area {
            let rows = || self.state.rows().iter().filter(|r| category(r) == c);
            let on = rows().filter(|r| r.in_use()).count();
            let sub = format!("{} · {on} {}", many(rows().count(), t.tx("1 ajuste", "1 change"), t.tx("{n} ajustes", "{n} changes")), t.tx("em uso", "in use"));
            let (icon, tint) = area_look(c);
            let here = ui::here(ui.ctx());
            ui::set_here(ui.ctx(), ui::Here { icon, tint, ..here });
            if ui::inner(ui, t.tx("Voltar às áreas", "Back to the areas"), t.t(&format!("darkos.cat.{c}")), &sub, |ui| self.all(ui, t, &rows().collect::<Vec<_>>(), false, &mut ask)) {
                return self.go(ui, Tab::Changes);
            }
            list(ui, t, rows(), ready, &mut ask);
        } else {
            let q = plain(self.search.trim());
            let mut open = None;
            ui.horizontal(|ui| {
                ui::search(ui, &mut self.search, t.tx("Procurar um ajuste", "Find a change"), 300.0);
                ui::at_right(ui, |ui| {
                    let found: Vec<&Row> = self.state.rows().iter().filter(|r| hit(r, &q)).collect();
                    self.all(ui, t, &found, !q.is_empty(), &mut ask);
                });
            });
            ui.add_space(4.0);
            if q.is_empty() || self.state.rows.is_none() {
                if self.areas(ui, t, &mut open) {
                    self.stale = true;
                }
            } else if !self.state.rows().iter().any(|r| hit(r, &q)) {
                ui::empty(ui, "Search", t.t("darkos.change.none"), t.tx("Tente outra palavra.", "Try another word."), |_| {});
            } else {
                list(ui, t, self.state.rows().iter().filter(|r| hit(r, &q)), ready, &mut ask);
            }
            if open.is_some() {
                self.go(ui, Tab::Changes);
                self.area = open;
            }
        }
        if let Some((ids, apply)) = ask {
            self.ask_change(t, ids, apply);
        }
    }

    /// Applies all of a list. The ones that weaken security are only applied one by one.
    fn all(&self, ui: &mut Ui, t: &I18n, l: &[&Row], found: bool, ask: &mut Option<(Vec<String>, bool)>) {
        let ids: Vec<String> = l.iter().filter(|r| !r.on() && !r.absent && !r.security && !r.profiles.is_empty()).map(|r| r.id.clone()).collect();
        if !ids.is_empty() && ui::act(ui, "Check", &format!("{} ({})", if found { t.tx("Aplicar os encontrados", "Apply the ones found") } else { t.tx("Aplicar todos", "Apply all") }, ids.len()), self.ready()).clicked() {
            *ask = Some((ids, true));
        }
    }

    fn profiles(&mut self, ui: &mut Ui, t: &I18n) {
        if self.state.rows.is_none() {
            let e = self.state.unread().map(|e| crate::explain(t, e));
            self.stale |= ui::waiting(ui, t, e.as_deref(), 3, 110.0);
            return;
        }
        let darkos = self.state.env().is_some_and(|e| e.darkos);
        let active = self.state.profile().to_string();
        let shown = PROFILES.into_iter().find(|p| if self.preview.is_empty() { *p == active } else { *p == self.preview }).unwrap_or(PROFILES[0]);
        ui::grid(ui, 240.0, 3, |ui, n| {
            let p = PROFILES[n];
            let (icon, tint) = profile_icon(p);
            let name = profile_name(t, darkos, p);
            let mark = (active == p).then(|| (t.t("darkos.profile.active"), P.ok));
            if card(ui, Card { tall: 116.0, on: shown == p, mark, ..Card::new(icon, tint, &name, "") }).clicked() {
                self.preview = p;
            }
        });
        let k = if darkos { format!("darkos.profile.{shown}.desc") } else { format!("darkos.win.profile.{shown}.desc") };
        ui.label(RichText::new(t.t(&k)).size(13.0).color(P.soft));
        ui.add_space(4.0);
        let (add, undo) = darkos::diff(self.state.rows(), shown);
        if add.is_empty() && undo.is_empty() {
            return ui::empty(ui, "Check", t.t("darkos.profile.noDiff"), "", |_| {});
        }
        let mut sides = vec![("darkos.profile.willApply", &add, "Plus", P.ok), ("darkos.profile.willRevert", &undo, "Undo2", P.soft)];
        sides.retain(|s| !s.1.is_empty());
        ui::grid(ui, 300.0, sides.len(), |ui, n| {
            let (k, l, icon, color) = sides[n];
            ui::section(ui, &format!("{} ({})", t.t(k), l.len()));
            ui::card(ui, |ui| egui::ScrollArea::vertical().id_salt(k).max_height(260.0).auto_shrink([false, true]).show_rows(ui, 20.0, l.len(), |ui, r| for r in &l[r] {
                ui.horizontal(|ui| {
                    let weak = r.security && icon == "Plus"; // undoing it makes this PC safer
                    ui::icon(ui, if weak { "ShieldAlert" } else { icon }, 14.0, if weak { P.warn } else { color });
                    // the first sentence says what it does; the reasons are under the pointer
                    let what = r.text.split_once(". ").map_or(r.text.trim_end_matches('.'), |s| s.0);
                    ui.add(egui::Label::new(RichText::new(what).size(12.5).color(P.soft)).truncate()).on_hover_text(&r.text);
                });
            }));
        });
        ui.add_space(4.0);
        let text = format!("{}: {}\n{}: {}\n\n{}", t.t("darkos.profile.willApply"), add.len(), t.t("darkos.profile.willRevert"), undo.len(), t.tx("Leva alguns minutos. Você pode voltar em Recuperação.", "Takes a few minutes. You can go back in Recovery."));
        let risky: Vec<String> = add.iter().filter(|r| r.security).map(|r| r.text.clone()).collect();
        if ui::go(ui, "Check", if active == shown { t.tx("Completar este perfil", "Complete this profile") } else { t.t("darkos.profile.switch") }, self.ready()).clicked() {
            self.ask = Some(Ask { risky, ..Ask::new(&profile_name(t, darkos, shown), text, t.t("darkos.profile.confirm"), Act::Profile(shown.into())) });
        }
    }

    fn recovery(&mut self, ui: &mut Ui, t: &I18n) {
        let ready = self.ready();
        let mut ask = None;
        pieces::hero(ui, P.peach, "LifeBuoy", None, t.t("darkos.recovery.allTitle"), t.tx("Desfaz os ajustes que têm volta e reinstala os apps que eles removeram.", "Undoes the changes that have a way back and reinstalls the apps they removed."), |ui| {
            if ui::risk(ui, "RotateCcw", t.t("darkos.recovery.allButton"), ready).clicked() {
                ask = Some(Ask::new(t.t("darkos.recovery.allTitle"), format!("{}\n\n{}", t.t("darkos.recovery.allConfirm"), t.tx("Os apps removidos são reinstalados pela cópia guardada ou pela Microsoft Store.", "Removed apps are reinstalled from the saved copy or the Microsoft Store.")), t.t("darkos.recovery.allButton"), Act::Original));
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui::section(ui, t.t("darkos.snap.title"));
            ui::tip(ui, t.t("darkos.snap.hint"));
        });
        let label = darkos::label(&self.snap_name);
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.snap_name).hint_text(t.t("darkos.snap.labelPlaceholder")).desired_width(320.0).char_limit(80));
            crate::named(&r, t.t("darkos.snap.labelPlaceholder"));
            if ui::act(ui, "Camera", t.t("darkos.snap.create"), label.is_some() && ready).clicked() && let (Some(label), Some(env)) = (label, self.state.env().cloned()) {
                self.snap_name.clear();
                let ok = t.t("darkos.result.ok").to_string();
                self.work.start(ui.ctx(), move |l| Done::Text(darkos::call(&env, "New-DarkOSSnapshot", &json!({ "Label": label }), 10, |f, m| {
                    l.part(Some(f));
                    l.line(m);
                }).and_then(|v| if v["id"].is_string() { Ok(ok) } else { Err(String::new()) })));
            }
        });
        let l = crate::list(&self.state.said[SNAPS]);
        if self.waits(ui, t, SNAPS) {
        } else if l.is_empty() {
            ui::help(ui, t.t("darkos.snap.none"));
        } else {
            pieces::group(ui, |ui| for s in l.iter().rev() {
                let (id, name) = (crate::text(s, "id"), crate::text(s, "label"));
                let button = t.t("darkos.snap.restore");
                let mut hit = false;
                let r = ui::row(ui, id, &format!("{button}: {name}"), false, 48.0, |ui| {
                    ui::at_right(ui, |ui| hit = ui::act(ui, "Restore", button, ready).clicked());
                    ui::glyph(ui, "Camera", P.teal, 30.0);
                    ui.add_space(4.0);
                    ui::lines(ui, name, &stamp(t, crate::text(s, "ts")));
                });
                if hit || ready && r.clicked() {
                    ask = Some(Ask::new(name, t.t("darkos.snap.restoreConfirm"), button, Act::Snapshot(id.into())));
                }
            });
        }
        ui.add_space(8.0);
        let back = |l: Vec<String>| Some(Ask::new(&format!("{} ({})", t.t("darkos.recovery.restore"), l.len()), l.join("\n"), t.t("darkos.recovery.restore"), Act::Apps(l)));
        let free = !self.work.running();
        let can: Vec<String> = self.state.apps.iter().filter(|a| a.restorable && !a.installed).map(|a| a.name.clone()).collect();
        ui.horizontal(|ui| {
            ui::section(ui, t.t("darkos.recovery.appsTitle"));
            ui::tip(ui, t.t("darkos.recovery.appsHint"));
            ui::at_right(ui, |ui| if can.len() > 1 && ui::act(ui, "Restore", &format!("{} ({})", t.tx("Restaurar todos", "Restore all"), can.len()), free).clicked() {
                ask = back(can);
            });
        });
        if self.waits(ui, t, APPS) {
        } else if self.state.apps.is_empty() {
            ui::help(ui, t.t("darkos.recovery.noApps"));
        } else {
            pieces::group(ui, |ui| for a in &self.state.apps {
                let mut hit = false;
                ui::row(ui, &a.name, app_name(t, &a.name), false, 40.0, |ui| {
                    ui::at_right(ui, |ui| if a.installed {
                        ui::badge(ui, t.t("darkos.recovery.installed"), P.ok);
                    } else if a.restorable {
                        hit = ui::act(ui, "Restore", t.t("darkos.recovery.restore"), free).clicked();
                        if a.store {
                            ui.label(RichText::new("Microsoft Store").size(12.0).color(P.muted));
                        }
                    } else {
                        ui.label(RichText::new(t.t("darkos.recovery.noPayload")).size(12.0).color(P.muted));
                    });
                    ui::icon(ui, "Package", 16.0, P.peach);
                    ui.add_space(4.0);
                    ui::lines(ui, app_name(t, &a.name), "");
                });
                if hit {
                    ask = back(vec![a.name.clone()]);
                }
            });
        }
        if ask.is_some() {
            self.ask = ask;
        }
    }

    /// Draws what stands for an answer that did not come. True: there is nothing else to draw.
    fn waits(&mut self, ui: &mut Ui, t: &I18n, n: usize) -> bool {
        let s = &self.state;
        if !s.said[n].is_null() || !s.open[n] && s.errors[n].is_none() {
            return false;
        }
        let e = s.errors[n].as_ref().map(|e| crate::explain(t, e));
        self.stale |= ui::waiting(ui, t, e.as_deref(), 2, 44.0);
        true
    }

    fn problems(&mut self, ui: &mut Ui, t: &I18n) {
        ui::section(ui, t.t("darkos.fail.title"));
        let l = self.state.failures();
        let ready = self.ready();
        let mut again = None;
        if self.waits(ui, t, FAILS) {
        } else if l.is_empty() {
            ui::empty(ui, "ShieldCheck", t.t("darkos.fail.none"), t.tx("Quando um ajuste não puder ser feito, o motivo aparece aqui.", "When a change cannot be made, the reason shows up here."), |_| {});
        } else {
            pieces::group(ui, |ui| for f in &l {
                let (id, error) = (crate::text(f, "id"), crate::text(f, "error"));
                let row = self.state.rows().iter().find(|r| r.id == id);
                let name = row.map_or(id, |r| &r.text);
                ui::row(ui, id, name, false, 50.0, |ui| {
                    ui::at_right(ui, |ui| {
                        if row.is_some_and(|r| !r.profiles.is_empty()) && ui::act(ui, "RefreshCw", t.tx("Tentar de novo", "Try again"), ready).clicked() {
                            again = Some(id.to_string());
                        }
                        ui.label(RichText::new(stamp(t, crate::text(f, "ts"))).size(12.0).color(P.muted));
                    });
                    ui::icon(ui, "AlertTriangle", 17.0, P.bad);
                    ui.add_space(4.0);
                    ui::lines(ui, name, error).on_hover_text(error);
                });
            });
        }
        if let Some(id) = again {
            self.ask_change(t, vec![id], true);
        }
        ui.add_space(8.0);
        let help = format!("{} {}", t.tx("Junta em um .zip o registro, os logs e a lista de ajustes, sem senhas.", "Puts the record, the logs and the list of changes in a .zip, without passwords."), t.tx("Ele fica neste PC e traz o nome do computador e do usuário: confira antes de compartilhar.", "It stays on this PC and holds the computer and user names: look at it before sharing."));
        ui::card(ui, |ui| ui::setting(ui, "Archive", t.t("darkos.diag.title"), &help, |ui| if ui::act(ui, "Save", t.t("darkos.diag.export"), !self.work.running()).clicked() {
            let name = format!("darkos-diagnostico-{}.zip", chrono::Local::now().format("%Y%m%d-%H%M"));
            self.pick.open(ui.ctx(), move |d| d.add_filter("ZIP", &["zip"]).set_file_name(name).save_file().map(Pick::Zip));
        }));
    }

    fn export(&mut self, ctx: &Context, t: &I18n, p: PathBuf) {
        let Some(env) = self.state.env().cloned() else { return };
        let ok = t.t("darkos.diag.saved").to_string();
        self.work.start(ctx, move |_| Done::Text((|| {
            let s = p.display().to_string();
            if s.chars().count() > 259 || !s.to_lowercase().ends_with(".zip") {
                return Err("invalid path".into());
            }
            let start = std::time::SystemTime::now() - Duration::from_secs(2);
            darkos::call(&env, "Export-DarkOSDiagnostics", &json!({ "Destination": s }), 10, |_, _| {})?;
            // an old file with this name does not count
            let fresh = std::fs::metadata(&p).and_then(|m| m.modified()).is_ok_and(|m| m >= start);
            if !fresh {
                return Err(String::new());
            }
            sys::show_in_folder(&p);
            Ok(format!("{ok} {s}"))
        })()));
    }

    // ---- the ISO and the USB drive, with or without the module

    fn install(&mut self, ui: &mut Ui, t: &I18n) {
        if self.release.is_none() && !self.release_job.running() {
            self.release_job.start(ui.ctx(), media::latest);
        }
        if self.drives.is_none() && !self.drives_job.running() && !self.work.running() {
            self.drives_job.start(ui.ctx(), || (media::drives(), media::isos()));
        }
        let busy = self.work.running();
        let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().to_string();
        let update = self.release.as_ref().and_then(|r| r.as_ref().ok()).filter(|_| self.state.env().is_some_and(|e| e.darkos)).map(|r| media::newer(&r.build, &self.state.here.build));
        let (title, line) = match update {
            Some(true) => (t.t("darkos.rel.update"), t.t("darkos.rel.bodyOn")),
            Some(false) => (t.t("darkos.rel.current"), t.t("darkos.rel.bodyOn")),
            None => (t.tx("Instale o DarkOS neste ou em outro PC", "Install DarkOS on this or another PC"), t.t("darkos.rel.bodyGet")),
        };
        pieces::hero(ui, P.corona, "Disc", None, title, line, |ui| if ui::act(ui, "FileText", t.t("darkos.rel.notes"), true).clicked() {
            sys::open_url(media::PAGE);
        });
        ui.add_space(4.0);

        let info = match &self.release {
            Some(Ok(r)) => [("darkos.rel.version", &r.version), ("darkos.rel.build", &r.build), ("darkos.rel.date", &r.date)].iter().filter(|x| !x.1.is_empty()).map(|(k, v)| format!("{} {v}", t.t(k))).collect::<Vec<_>>().join(" · "),
            Some(Err(e)) => format!("{} {}", t.tx("Não foi possível consultar a versão publicada.", "The published version could not be read."), crate::explain(t, e)),
            None => t.t("darkos.rel.loading").into(),
        };
        step(ui, "Download", P.sky, t.tx("1. Baixe a ISO", "1. Download the ISO"), &info, |ui| {
            if self.download.running() {
                self.download.progress(ui, t.tx("Baixando a ISO", "Downloading the ISO"));
                if ui::act(ui, "X", t.t("darkos.confirm.cancel"), true).clicked() {
                    self.download.stop();
                }
                return;
            }
            ui.horizontal(|ui| match &self.release {
                None => _ = ui::spinner(ui),
                Some(Err(_)) => if ui::act(ui, "RefreshCw", t.tx("Tentar de novo", "Try again"), true).clicked() {
                    self.release = None;
                },
                Some(Ok(r)) => {
                    // once there is a file, going on is what matters
                    let hit = if self.iso.is_none() { ui::go(ui, "Download", t.t("darkos.rel.download"), true) } else { ui::act(ui, "Download", t.t("darkos.rel.download"), true) };
                    if hit.clicked() {
                        self.msg = None;
                        let r = r.clone();
                        self.download.start(ui.ctx(), move |l| fetch(&r, l));
                    }
                    ui::tip(ui, t.tx("Vai para a pasta Downloads e é conferida com o SHA-256 publicado no site.", "It goes to the Downloads folder and is checked against the SHA-256 published on the site."));
                }
            });
        });

        let told = self.official.as_ref().filter(|o| Some(&o.0) == self.iso.as_ref()).map(|o| o.1);
        let line = match (&self.iso, told) {
            (None, _) => t.tx("A que você baixou acima, ou uma que já está neste PC", "The one you downloaded above, or one already on this PC"),
            (_, Some(true)) => t.t("darkos.usb.official"),
            (_, Some(false)) => t.t("darkos.usb.notOfficial"),
            _ => t.tx("Confira com o site para ter certeza de que é a original", "Check it with the site to be sure it is the original"),
        };
        step(ui, if told == Some(true) { "ShieldCheck" } else { "Disc" }, match told { Some(true) => P.ok, Some(false) => P.warn, None => P.teal }, t.tx("2. Escolha a ISO", "2. Choose the ISO"), line, |ui| {
            ui.horizontal_wrapped(|ui| {
                if !self.isos.is_empty() || self.iso.is_some() {
                    let cur = self.iso.as_deref().map_or("--".into(), name);
                    let wide = (ui.available_width() - 20.0).min(320.0);
                    let combo = ui::combo("usb-iso").width(wide).truncate().selected_text(cur).show_ui(ui, |ui| for i in &self.isos {
                        ui::choice(ui, &mut self.iso, Some(i.clone()), name(i));
                    });
                    crate::named(&combo.response, t.t("darkos.usb.iso"));
                }
                if ui::act(ui, "FolderOpen", t.t("darkos.usb.pickIso"), true).clicked() {
                    self.pick.open(ui.ctx(), |d| d.add_filter("ISO", &["iso"]).pick_file().map(Pick::Iso));
                }
                let sha = self.release.as_ref().and_then(|r| r.as_ref().ok()).map(|r| r.sha256.clone());
                if told.is_none() && let (Some(p), Some(sha)) = (self.iso.clone(), sha) && ui::act(ui, "ShieldCheck", t.t("darkos.usb.verify"), !busy).clicked() {
                    self.work.start(ui.ctx(), move |l| {
                        l.line(p.display().to_string());
                        let r = web::sha256_file(&p).map(|h| h == sha).map_err(|e| e.to_string());
                        Done::Hash(p, r)
                    });
                }
            });
        });

        let line = match &self.drives {
            None => t.t("darkos.usb.searching").to_string(),
            Some(Err(e)) => crate::explain(t, e),
            Some(Ok(l)) if l.is_empty() => t.t("darkos.usb.noDisk").into(),
            _ => t.tx("De 8 GB ou mais. Tudo o que está nele será apagado.", "8 GB or more. Everything on it will be erased.").into(),
        };
        step(ui, "Usb", P.peach, t.tx("3. Escolha o pendrive", "3. Choose the USB drive"), &line, |ui| {
            if let Some(Ok(l)) = &self.drives && !l.is_empty() {
                ui::grid(ui, 240.0, l.len(), |ui, n| {
                    let d = &l[n];
                    let on = self.drive.as_ref().is_some_and(|o| o.number == d.number);
                    let line = format!("{}  {}", t.bytes(d.size as f64), d.letters);
                    if card(ui, Card { on, ..Card::new("Usb", P.peach, &d.name, &line) }).clicked() && !busy {
                        (self.drive, self.erase) = (Some(d.clone()), false);
                    }
                });
            }
            if ui::act(ui, "RefreshCw", t.t("darkos.usb.refresh"), !self.drives_job.running() && !busy).clicked() {
                self.drives = None;
            }
        });

        step(ui, "Zap", P.rose, t.tx("4. Grave e ligue o PC por ele", "4. Write it and start the PC from it"), t.t("darkos.usb.howBoot"), |ui| {
            let (Some(d), Some(iso)) = (self.drive.clone(), self.iso.clone()) else { return };
            if media::holds(&d, &iso) {
                return ui::notice(ui, P.warn, &crate::explain(t, "iso-inside"));
            }
            let q = t.t("darkos.usb.confirm").replace("{d}", &format!("{} {}", d.name, d.letters)).replace("{s}", &t.bytes(d.size as f64));
            ui::check(ui, &mut self.erase, q);
            if ui::risk(ui, "Usb", t.t("darkos.usb.write"), self.erase && !busy).clicked() {
                let warn = match told {
                    Some(true) => String::new(),
                    Some(false) => format!("\n\n{}", t.t("darkos.usb.notOfficial")),
                    None => format!("\n\n{}", t.tx("Esta ISO ainda não foi conferida com o site. Para ter certeza de que é a original, cancele e use \"Conferir com o site\".", "This ISO was not compared with the site yet. To be sure it is the original, cancel and use \"Check with the site\".")),
                };
                let text = format!("{} {}\nISO: {}{warn}\n\n{}", d.name, t.bytes(d.size as f64), name(&iso), t.tx("Tudo o que está nele se perde e não pode ser recuperado.", "Everything on it is lost and cannot be recovered."));
                self.ask = Some(Ask::new(t.t("darkos.usb.write"), text, t.t("darkos.usb.write"), Act::Usb(d, iso)));
            }
        });
    }

    fn system(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let s = cx.sensors.snapshot();
        let pct = |v: Option<f32>| v.map_or("--".into(), |v| format!("{}%", t.num(f64::from(v), 0)));
        let v = [pct(s.cpu_load), pct(s.ram_pct()), if s.procs.is_empty() { "--".into() } else { s.procs.len().to_string() }, format!("{} h {} min", s.uptime / 3600, s.uptime / 60 % 60)];
        let l = [("Cpu", theme::part::cpu(), "darkos.sys.live.cpu", s.cpu_load), ("MemoryStick", theme::part::ram(), "darkos.sys.live.mem", s.ram_pct()), ("Activity", P.rose, "darkos.sys.live.processes", None), ("Clock", P.lime, "darkos.sys.live.uptime", None)];
        ui::grid(ui, 180.0, 4, |ui, n| {
            let (icon, tint, label, level) = l[n];
            ui::metric(ui, Metric { icon, tint, label: t.t(label), value: &v[n], detail: "", level: level.map(|l| l / 100.0), alarm: n == 1, link: false });
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui::section(ui, t.t("darkos.sys.hw.power"));
            ui.label(RichText::new(&self.state.here.plan).size(12.5).color(P.muted));
        });
        let busy = self.work.running();
        let mut set: Option<Box<dyn FnOnce() -> Result<(), String> + Send>> = None;
        let plans = [("Battery", P.lime, power::BALANCED, "darkos.sys.hw.balanced", t.tx("Acompanha o que você faz", "Follows what you do")), ("Gauge", P.sky, power::HIGH, "darkos.sys.hw.high", t.tx("Responde antes, gasta mais", "Answers sooner, uses more")), ("Zap", P.peach, power::ULTIMATE, "darkos.sys.hw.ultimate", t.tx("Sem economia nenhuma", "No saving at all"))];
        ui::grid(ui, 220.0, 3, |ui, n| {
            let (icon, tint, g, name, line) = plans[n];
            let on = self.state.here.active == Some(g);
            if card(ui, Card { on, ..Card::new(icon, tint, t.t(name), line) }).clicked() && !busy && !on {
                set = Some(Box::new(move || power::set(g)));
            }
        });
        if self.state.here.old_plan && ui::act(ui, "Undo2", t.t("darkos.sys.hw.restore"), !busy).clicked() {
            set = Some(Box::new(power::restore));
        }
        if let Some(f) = set {
            let ok = t.t("darkos.sys.hw.powerApplied").to_string();
            self.work.start(ui.ctx(), move |_| {
                let r = f().map(|()| ok);
                Done::Plan(here(), r)
            });
        }
        ui.add_space(8.0);
        ui::section(ui, t.tx("Este PC", "This PC"));
        let mut l = vec![(t.t("darkos.sys.hw.cpu").to_string(), s.cpu_name.to_string())];
        l.extend(s.gpus.iter().map(|g| (t.t("darkos.sys.hw.gpu").into(), if g.driver.is_empty() { g.name.to_string() } else { format!("{}  ·  driver {}", g.name, g.driver) })));
        l.push((t.t("darkos.ov.build").into(), self.state.here.build.clone()));
        ui::card(ui, |ui| {
            ui::facts(ui, "dk-pc", &l);
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| for (icon, id) in [("Activity", "monitor"), ("Zap", "optimizer"), ("Cpu", "driver")] {
                if ui::act(ui, icon, nav::name(t, id), true).clicked() {
                    *cx.go = Some(id);
                }
            });
        });
        if self.state.env().is_some_and(|e| e.darkos) {
            ui.add_space(8.0);
            let ready = self.ready();
            // Windows only lets the person change this one, in its own window, and that window needs Defender's services
            ui::card(ui, |ui| ui::setting(ui, "ShieldCheck", t.tx("Controle Inteligente de Aplicativos", "Smart App Control"), t.tx("Vem desligado. Ligue antes o Defender em Ajustes > Privacidade e reinicie. Depois, mude aqui na Segurança do Windows.", "Comes switched off. First turn Defender on in Changes > Privacy and restart. Then change it here in Windows Security."), |ui| if ui::act(ui, "ExternalLink", t.tx("Abrir", "Open"), !self.state.here.shield_off).clicked() {
                sys::open_settings("windowsdefender://smartapp");
            }));
            ui.add_space(8.0);
            ui::card(ui, |ui| ui::setting(ui, "Puzzle", t.tx("Partes do Windows", "Parts of Windows"), t.tx("Traga de volta o que saiu da imagem, ou tire o que você não usa.", "Bring back what left the image, or take out what you do not use."), |ui| if ui::act(ui, "Restore", t.tx("Abrir", "Open"), true).clicked() {
                nav::go_to(cx, "setuphub", "components");
            }));
            ui.add_space(8.0);
            ui::card(ui, |ui| ui::setting(ui, "Globe", t.t("darkos.sys.edge.title"), t.t("darkos.sys.edge.desc"), |ui| if ui::act(ui, "Download", t.t("darkos.sys.edge.do"), ready).clicked() {
                self.ask = Some(Ask::new(t.t("darkos.sys.edge.title"), t.tx("Os bloqueios do DarkOS ao Edge serão desfeitos e o Edge será instalado pelo winget. Continuar?", "The DarkOS blocks on Edge will be undone and Edge will be installed by winget. Continue?"), t.t("darkos.sys.edge.do"), Act::Edge));
            }));
        }
    }

    fn finished(&mut self, t: &I18n, d: Done) {
        self.msg = Some(match d {
            Done::Changes(Ok(s)) => {
                self.tamper = s.tamper;
                let mut l = vec![];
                if s.ok > 0 {
                    l.push(format!("{} {}", s.ok, t.tx("concluídos e verificados.", "done and verified.")));
                }
                if s.pending > 0 {
                    l.push(format!("{} {}", s.pending, t.tx("só podem ser confirmados depois de reiniciar.", "can only be confirmed after a restart.")));
                }
                if s.skipped > 0 {
                    l.push(format!("{} {}", s.skipped, t.tx("de segurança foram ignorados.", "security ones were skipped.")));
                }
                if !s.failed.is_empty() {
                    l.push(format!("{} {} {}", s.failed.len(), t.tx("falharam:", "failed:"), s.failed.iter().take(4).map(|f| format!("{} ({})", self.state.rows().iter().find(|r| r.id == f.0).map_or(&f.0, |r| &r.text), f.1)).collect::<Vec<_>>().join("; ")));
                }
                if s.ok + s.pending > 0 {
                    activity::add("darkos", "DarkOS", &l.join(" "));
                }
                if s.same {
                    l.push(t.tx("Nada precisou mudar: já estava assim.", "Nothing had to change: it was like that already.").into());
                }
                (s.failed.is_empty() && !l.is_empty(), if l.is_empty() { t.t("darkos.result.fail").into() } else { l.join(" ") })
            }
            Done::Text(Ok(s)) => {
                activity::add("darkos", "DarkOS", &s);
                (true, s)
            }
            Done::Plan(h, r) => {
                self.state.here = h;
                self.msg = Some(r.map_or_else(|e| (false, crate::explain(t, &e)), |s| (true, s)));
                return;
            }
            Done::Changes(Err(e)) => (false, crate::explain(t, &e)),
            Done::Text(Err(e)) => {
                let (code, more) = e.split_once('|').unwrap_or((&e, ""));
                let k = match code {
                    "admin" => "admin",
                    "not-usb" => "notUsb",
                    "changed" => "changed",
                    "iso-missing" => "iso",
                    "busy" => "busy",
                    "failed" => "failed",
                    _ => "",
                };
                (false, if k.is_empty() { crate::explain(t, &e) } else { format!("{} {more}", t.t(&format!("darkos.usb.err.{k}"))) })
            }
            Done::Hash(p, r) => match r {
                Ok(ok) => {
                    self.official = Some((p, ok));
                    return;
                }
                Err(e) => (false, e),
            },
        });
        self.drives = None;
        self.writing = false;
        self.erase = false; // the same drive again is asked about again
        self.stale = true;
    }

    fn question(&mut self, ctx: &Context, t: &I18n) {
        let Some(mut a) = self.ask.take() else { return };
        if !a.risky.is_empty() {
            // a box to tick, which `ui::confirm` does not have
            let mut answer = None;
            let modal = ui::modal(ctx, egui::Id::unique("dk-risk")).show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(RichText::new(t.t("darkos.security.title")).font(theme::semibold(16.0)).color(P.warn));
                let only = matches!(&a.act, Act::Change(ids, _) if ids.len() == a.risky.len());
                if !only {
                    ui.label(RichText::new(&a.title).font(theme::medium(13.5)).color(P.strong));
                    ui.label(&a.text);
                    ui.add_space(6.0);
                }
                ui.label(t.t("darkos.security.body"));
                egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| for r in &a.risky {
                    ui.label(RichText::new(r).size(12.5).color(P.soft));
                });
                ui::check(ui, &mut a.accept, t.t("darkos.security.accept"));
                if !a.accept && !only {
                    ui::help(ui, t.t("darkos.security.skip"));
                }
                ui.horizontal(|ui| {
                    if ui::risk(ui, "ShieldAlert", &a.button, a.accept || !only).clicked() {
                        answer = Some(true);
                    }
                    if ui::button(ui, t.t("darkos.confirm.cancel"), true).clicked() {
                        answer = Some(false);
                    }
                });
            });
            if modal.should_close() {
                answer = answer.or(Some(false));
            }
            match answer {
                None => self.ask = Some(a),
                Some(true) => self.run(ctx, t, a.act, a.accept),
                Some(false) => {}
            }
            return;
        }
        if matches!(a.act, Act::Update(_)) {
            let mut answer = None;
            let modal = ui::modal(ctx, egui::Id::unique("dk-update")).show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(RichText::new(&a.title).font(theme::semibold(16.0)).color(P.strong));
                ui.label(&a.text);
                ui.add_space(6.0);
                ui::check(ui, &mut a.accept, t.tx("Usar também o tema novo: papel de parede e cor de destaque", "Also use the new theme: wallpaper and accent colour"));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui::go(ui, "Download", &a.button, true).clicked() {
                        answer = Some(true);
                    }
                    if ui::button(ui, t.t("darkos.confirm.cancel"), true).clicked() {
                        answer = Some(false);
                    }
                });
            });
            match answer.or(modal.should_close().then_some(false)) {
                None => self.ask = Some(a),
                Some(true) => self.run(ctx, t, a.act, a.accept),
                Some(false) => {}
            }
            return;
        }
        match ui::confirm(ctx, t, "dk-ask", &a.title, &a.text, &a.button) {
            None => self.ask = Some(a),
            Some(true) => self.run(ctx, t, a.act, false),
            Some(false) => {}
        }
    }
}

/// The names the Microsoft Store shows for what the catalogue removes.
fn app_name<'a>(t: &I18n, package: &'a str) -> &'a str {
    match package {
        "Clipchamp.Clipchamp" => "Clipchamp",
        "Microsoft.BingNews" => t.tx("Notícias", "News"),
        "Microsoft.BingSearch" => "Microsoft Bing",
        "Microsoft.BingWeather" => t.tx("Clima", "Weather"),
        "Microsoft.MicrosoftOfficeHub" => "Microsoft 365 Copilot",
        "Microsoft.MicrosoftSolitaireCollection" => "Solitaire Collection",
        "Microsoft.OutlookForWindows" => "Outlook",
        "Microsoft.PowerAutomateDesktop" => "Power Automate",
        "Microsoft.Todos" => "Microsoft To Do",
        "Microsoft.Windows.DevHome" => "Dev Home",
        "Microsoft.WindowsAlarms" => t.tx("Relógio", "Clock"),
        "Microsoft.WindowsFeedbackHub" => t.tx("Hub de Comentários", "Feedback Hub"),
        "Microsoft.WindowsSoundRecorder" => t.tx("Gravador de Som", "Sound Recorder"),
        "Microsoft.YourPhone" => t.tx("Vincular ao Celular", "Phone Link"),
        "Microsoft.ZuneMusic" => "Media Player",
        "MicrosoftCorporationII.QuickAssist" => t.tx("Assistência Rápida", "Quick Assist"),
        "MSTeams" => "Microsoft Teams",
        "Microsoft.GetHelp" => t.tx("Obter Ajuda", "Get Help"),
        "MicrosoftWindows.CrossDevice" => t.tx("Experiência entre dispositivos", "Cross Device Experience"),
        "MicrosoftWindows.Client.WebExperience" => "Widgets",
        "Microsoft.MicrosoftStickyNotes" => t.tx("Notas Autoadesivas", "Sticky Notes"),
        "Microsoft.Windows.Photos" => t.tx("Fotos", "Photos"),
        "Microsoft.WindowsCamera" => t.tx("Câmera", "Camera"),
        "Microsoft.GamingApp" => "Xbox",
        "Microsoft.XboxGamingOverlay" => "Xbox Game Bar",
        "Microsoft.XboxSpeechToTextOverlay" => t.tx("Voz para texto do Xbox", "Xbox speech to text"),
        "Microsoft.XboxIdentityProvider" => t.tx("Entrar com o Xbox", "Xbox sign-in"),
        "Microsoft.Xbox.TCUI" => t.tx("Convites do Xbox", "Xbox invitations"),
        x => x,
    }
}

/// An area of the changes, small: its name comes to the mouse and to the screen reader.
fn spot(ui: &mut Ui, c: &str, name: &str) -> egui::Response {
    let (icon, tint) = area_look(c);
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(38.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::BASE);
    ui::glyph_at(ui, icon, tint, r.shrink(1.0 - hot), hot);
    resp.on_hover_text(name)
}

/// The card of DarkOS on the home page: its lily in a ring, its name, how it is, and the buttons, from the right.
fn banner(ui: &mut Ui, share: f32, name: &str, tone: Option<Color32>, line: &str, actions: impl FnOnce(&mut Ui)) {
    motion::staged(ui, |ui| {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 84.0), Sense::hover());
        ui.painter().add(ui::plate(r, P.card, P.line));
        let c = r.left_center() + vec2(48.0, 0.0);
        ui::glow(ui, r.shrink(1.0), c, 300.0, P.corona, 0.13);
        let dial = Rect::from_center_size(c, Vec2::splat(58.0));
        ui::ring(&mut ui.new_child(UiBuilder::new().id_salt("ring").max_rect(dial)), 58.0, Some(share), P.corona, name, "");
        ui::icon_lit(ui, "Lily", c, 27.0, P.corona, 1.0);
        let mut ui = ui.new_child(UiBuilder::new().id_salt("words").max_rect(r.with_min_x(dial.right() + 16.0).shrink2(vec2(14.0, 6.0))).layout(Layout::left_to_right(Align::Center)));
        ui::at_right(&mut ui, |ui| actions(ui));
        let (at, wide) = (ui.cursor().min.x, ui.available_width());
        let title = ui::text_in(&ui, name, theme::display(20.0), P.strong, wide, 1);
        let line = ui::text_in(&ui, line, FontId::proportional(12.5), P.soft, wide - 14.0, 2);
        let y = r.center().y - (title.size().y + 2.0 + line.size().y) / 2.0;
        let below = y + title.size().y + 2.0;
        let mut x = at;
        if let Some(tone) = tone {
            ui.painter().circle_filled(pos2(at + 4.0, below + 8.5), 3.5, tone);
            x += 14.0;
        }
        ui.painter().galley(pos2(at, y), title, P.strong);
        ui.painter().galley(pos2(x, below), line, P.soft);
    });
}

/// The top of the page: the eclipse of the wallpaper of DarkOS, and what is in effect as its light going round. `share`: how
/// much and the words inside.
fn stage(ui: &mut Ui, share: Option<(f32, &str)>, small: &str, title: &str, line: &str, actions: impl FnOnce(&mut Ui)) {
    motion::staged(ui, |ui| {
        let all = ui.available_width();
        let (r, _) = ui.allocate_exact_size(vec2(all, 204.0), Sense::hover());
        ui.painter().add(ui::plate(r, P.card, P.line));
        let side = if all < 620.0 { 104.0 } else { 150.0 };
        let c = pos2(r.right() - side, r.center().y);
        let pupil = if all < 620.0 { 46.0 } else { 60.0 };
        let id = egui::Id::unique("darkos-eye");
        let open = motion::grow(ui.ctx(), id, motion::SLOW);
        let turn = ui::calm(ui, id.with("turn"), share.map_or(0.62, |s| s.0)) * open;
        let left = Rect::from_min_max(r.min + vec2(26.0, 0.0), pos2(c.x - pupil - 24.0, r.bottom()));
        let title = ui::text_in(ui, title, theme::display(if all < 620.0 { 23.0 } else { 30.0 }), P.strong, left.width(), 2);
        let line = ui::text_in(ui, line, FontId::proportional(13.0), P.soft, left.width(), 2);
        // the needles end before the words
        let words = left.left() + title.size().x.max(line.size().x) + 12.0;
        let edge = |v: f32| (v / 34.0).clamp(0.0, 1.0);
        let light = |q: Pos2| ((q.x - words.min(c.x - pupil - 40.0)) / (all * 0.3).min(260.0)).clamp(0.0, 1.0).powi(2) * edge(r.right() - q.x) * edge(q.y - r.top()) * edge(r.bottom() - q.y);
        let p = eclipse::eye(ui, r.shrink(1.0), c, &eclipse::Eye { pupil, turn, open, woke: 0.0, alive: 0.0 }, light);
        match share {
            Some((_, words)) => {
                p.text(c - vec2(0.0, 5.0), egui::Align2::CENTER_CENTER, words, theme::display(pupil * 0.46), P.strong);
                p.text(c + vec2(0.0, pupil * 0.34), egui::Align2::CENTER_CENTER, small, FontId::proportional(11.0), P.soft);
            }
            None => _ = ui::icon_lit(ui, "Lily", c, pupil * 1.05, P.corona, 1.0),
        }
        let y = r.center().y - (title.size().y + 6.0 + line.size().y + 14.0 + 34.0) / 2.0;
        let (below, end) = (y + title.size().y + 6.0, y + title.size().y + line.size().y + 20.0);
        ui.painter().galley(pos2(left.left(), y), title, P.strong);
        ui.painter().galley(pos2(left.left(), below), line, P.soft);
        let mut ui = ui.new_child(UiBuilder::new().id_salt("actions").max_rect(Rect::from_min_max(pos2(left.left(), end), left.max)));
        ui.horizontal(actions);
    });
}

/// One step of the installer: what to do, how it stands, and what does it.
fn step(ui: &mut Ui, icon: &'static str, tint: Color32, title: &str, line: &str, add: impl FnOnce(&mut Ui)) {
    ui::card(ui, |ui| ui.horizontal_top(|ui| {
        ui::glyph(ui, icon, tint, 40.0);
        ui.add_space(6.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.label(RichText::new(title).font(theme::medium(14.0)).color(P.strong));
            ui.add(egui::Label::new(RichText::new(line).size(12.5).color(P.muted)).wrap());
            add(ui);
        });
    }));
}

fn hit(r: &Row, q: &str) -> bool {
    r.id.to_lowercase().contains(q) || plain(&r.text).contains(q)
}

/// Where a change is in effect, when that is not simply "here": what belongs to an account is in the one at the desktop and in
/// the profile of new ones, and each can differ.
fn place(r: &Row) -> Option<(&'static str, &'static str)> {
    if r.absent && !r.on() {
        return None;
    }
    match (r.on(), r.live, r.mine) {
        (true, Some(true), Some(false)) => Some(("sua conta tem outra escolha; vale para contas novas", "your account has another choice; in effect for new accounts")),
        (true, Some(false), Some(true)) => Some(("vale na sua conta, não em contas novas", "in effect in your account, not in new ones")),
        (true, Some(false), _) if !r.absent => Some(("não está valendo agora", "not in effect now")),
        (false, _, Some(true)) if r.left => Some(("ainda vale na sua conta", "still in effect in your account")),
        // nobody at the desktop, or a module from before that
        (true, Some(true), None) if r.fresh && nav::on_darkos() => Some(("para contas novas deste PC", "for new accounts on this PC")),
        _ => None,
    }
}

/// Changes, one per line, each with its way in or back.
fn list<'a>(ui: &mut Ui, t: &I18n, rows: impl Iterator<Item = &'a Row>, ready: bool, ask: &mut Option<(Vec<String>, bool)>) {
    pieces::group(ui, |ui| for r in rows {
        let (k, color) = status(r);
        let mut d: Vec<&str> = vec![];
        if !r.error.is_empty() {
            d.push(&r.error);
        }
        d.extend(place(r).map(|(pt, en)| t.tx(pt, en)));
        if r.security {
            d.push(t.tx("reduz a segurança", "weakens security"));
        }
        if r.reboot {
            d.push(t.t("darkos.change.reboot"));
        }
        let mut hit = false;
        let back = r.on() || r.left;
        let can = if back { r.reversible } else { !r.absent };
        ui::row(ui, &r.id, &r.text, false, if d.is_empty() { 42.0 } else { 52.0 }, |ui| {
            ui::at_right(ui, |ui| {
                if back {
                    hit = ui::act(ui, "Undo2", t.t("darkos.change.undo"), ready && can).on_disabled_hover_text(if can { t.tx("Espere o que está em andamento.", "Wait for what is running.") } else { t.tx("Este ajuste não pode ser desfeito.", "This change cannot be undone.") }).clicked();
                } else if can {
                    hit = ui::act(ui, "Check", if r.status == "reverted" { t.t("darkos.change.reapply") } else { t.tx("Aplicar", "Apply") }, ready).clicked();
                }
                ui::badge(ui, t.t(&format!("darkos.status.{k}")), color);
            });
            if r.security {
                ui::icon(ui, "ShieldAlert", 15.0, P.warn);
            }
            ui::lines(ui, &r.text, &d.join(" · ")).on_hover_text(format!("{}\n{}", r.text, r.id));
        });
        if hit {
            *ask = Some((vec![r.id.clone()], !back));
        }
    });
}

fn stamp(t: &I18n, s: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(s).map_or(s.to_string(), |d| crate::when(t, d.timestamp_millis()))
}

impl dh_core::Page for Page {
    fn open_tab(&mut self, t: &str) {
        self.area = CATEGORIES.into_iter().find(|c| *c == t);
        self.tab = match t {
            "system" => Tab::System,
            "changes" => Tab::Changes,
            "profiles" => Tab::Profiles,
            "recovery" | "snapshots" => Tab::Recovery,
            "failures" | "diagnostics" => Tab::Problems,
            "install" | "iso" | "usb" => Tab::Install,
            _ if self.area.is_some() => Tab::Changes,
            _ => Tab::Overview,
        };
    }

    fn widget(&mut self, ui: &mut Ui, cx: &mut Cx) {
        if nav::on_darkos() { self.card(ui, cx) } else { self.invite(ui, cx) }
    }

    fn hidden(&mut self, cx: &mut Cx) {
        cx.sensors.want_procs.store(false, Relaxed);
        if !self.work.running() {
            self.msg = None; // read here already: the card of the home page only tells what ended later
        }
    }

    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        (self.work.running() || self.download.running()).then(|| (t.tx("Trabalhando", "Working").into(), P.corona))
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        cx.sensors.want_procs.store(self.tab == Tab::System, Relaxed);
        self.listen(ui.ctx(), t);
        let module = !matches!(self.state.env, Some(Err(_)));
        let on = self.state.env().map_or_else(sys::is_darkos, |e| e.darkos);
        let sub = if module { nav::about(t, "darkos") } else { t.tx("O que ele é, como instalar e o que funciona sem ele", "What it is, how to install it and what works without it") };
        ui::page(ui, nav::name(t, "darkos"), sub, |ui| if ui::again(ui, t, self.job.running()) {
            self.stale = true;
        });
        if module {
            if self.state.said[BOOT]["rebootPending"] == true {
                ui::notice(ui, P.warn, &format!("{}. {}", t.t("darkos.reboot.title"), t.t("darkos.reboot.body")));
            }
            // a part that failed says so in its own place; the ones without a place, here
            for n in [RECORD, LIVE] {
                if let Some(e) = &self.state.errors[n] {
                    ui::notice(ui, P.warn, &format!("{}: {}", ASKS[n].0, crate::explain(t, e)));
                }
            }
        }
        if self.work.running() {
            ui::card(ui, |ui| self.work.progress(ui, if self.writing { t.tx("Gravando o pendrive. Não o tire nem desligue o PC.", "Writing the USB drive. Do not remove it or turn the PC off.") } else { t.t("darkos.busy") }));
        }
        crate::message(ui, &self.msg);
        if self.tamper {
            ui::notice(ui, P.warn, t.t("darkos.tamper.step"));
            if ui::act(ui, "ExternalLink", t.t("darkos.tamper.open"), true).clicked() {
                sys::open_settings("windowsdefender://threatsettings");
            }
        }
        let fails = self.state.failures().len();
        let problems = if fails > 0 { format!("{} ({fails})", t.t("darkos.tab.failures")) } else { t.t("darkos.tab.failures").into() };
        let mut l = vec![(Tab::Overview, "Gauge", t.t("darkos.tab.overview"))];
        if module {
            l.extend([
                (Tab::Changes, "Zap", t.tx("Ajustes", "Changes")),
                (Tab::Profiles, "Layers", t.t("darkos.tab.profiles")),
                (Tab::Recovery, "LifeBuoy", t.t("darkos.tab.recovery")),
                (Tab::Problems, "AlertTriangle", &problems),
            ]);
        }
        l.extend([(Tab::Install, "Disc", if on { t.tx("Versões", "Versions") } else { t.tx("Instalar", "Install") }), (Tab::System, "Cpu", t.tx("Sistema", "System"))]);
        let mut tab = if l.iter().any(|x| x.0 == self.tab) { self.tab } else { Tab::Overview };
        let was = tab;
        if self.area.is_some() && self.ask.is_none() && pieces::goes_back(ui) {
            self.go(ui, Tab::Changes);
        }
        ui::side(ui, &mut tab, &l, |ui, tab| match tab {
            Tab::Overview if !module => self.plain(ui, cx),
            Tab::Overview => self.overview(ui, t),
            Tab::Changes => self.changes(ui, t),
            Tab::Profiles => self.profiles(ui, t),
            Tab::Recovery => self.recovery(ui, t),
            Tab::Problems => self.problems(ui, t),
            Tab::Install => self.install(ui, t),
            Tab::System => self.system(ui, cx),
        });
        if tab != was {
            self.go(ui, tab);
        }
        self.question(ui.ctx(), t);
    }
}

impl Page {
    /// The part of `listen` that the card of the home page needs too.
    fn hear(&mut self, t: &I18n) {
        if let Some(r) = self.work.poll() {
            self.finished(t, r.unwrap_or_else(|()| Done::Text(Err(String::new()))));
            self.glanced = false;
        }
        let english = t.lang == dh_core::i18n::Lang::En;
        self.state.blind = !sys::elevated() && nav::pretend().is_none();
        if self.state.english != english {
            self.state.english = english;
            self.state.look();
        }
        for n in self.glance.poll() {
            if matches!(n, News::Answer(RECORD, _)) && let News::Answer(_, Ok(v)) = &n {
                self.newer = newer(v);
            }
            self.state.hear(n);
        }
    }

    /// The card of the home page on DarkOS: the version, what is in effect, and one click for what is not any more.
    fn card(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        self.hear(t);
        if !self.glanced && !self.glance.running() && !self.work.running() {
            self.glanced = true;
            self.glance.start(ui.ctx(), glance);
        }
        if self.work.running() {
            ui::card(ui, |ui| self.work.progress(ui, t.t("darkos.busy")));
            return ui.add_space(6.0);
        }
        let s = &self.state;
        if s.rows.is_none() {
            return; // the module could not be read, or not yet: the page says what happened
        }
        let version = crate::text(&s.said[RECORD], "darkosVersion");
        let on = s.rows().iter().filter(|r| r.in_use()).count();
        let lost = s.lost();
        // the areas with something in use, from the first
        let areas: Vec<(&str, String)> = CATEGORIES[..6].iter().filter_map(|c| {
            let n = s.rows().iter().filter(|r| category(r) == *c && r.in_use()).count();
            (n > 0).then(|| (*c, format!("{}: {n} {}", t.t(&format!("darkos.cat.{c}")), t.tx("em uso", "in use"))))
        }).collect();
        let read = !s.said[LIVE].is_null() && !s.blind;
        let line = if !lost.is_empty() {
            many(lost.len(), t.tx("1 ajuste deixou de valer: o Windows ou um programa desfez", "1 change is no longer in effect: Windows or a program undid it"), t.tx("{n} ajustes deixaram de valer: o Windows ou um programa desfez", "{n} changes are no longer in effect: Windows or a program undid them"))
        } else if read {
            t.tx("{n} ajustes em uso, todos valendo", "{n} changes in use, all of them in effect").replace("{n}", &on.to_string())
        } else {
            t.tx("{n} ajustes em uso", "{n} changes in use").replace("{n}", &on.to_string())
        };
        let (mut back, mut open, mut area) = (false, false, "");
        let new = self.newer.as_ref().map(|v| format!("{} {v}", t.tx("Atualizar para o", "Update to")));
        let tone = if lost.is_empty() { P.ok } else { P.warn };
        // whole when nothing of it was lost
        banner(ui, on as f32 / (on + lost.len()).max(1) as f32, &format!("DarkOS {version}"), Some(tone).filter(|_| read || !lost.is_empty()), &line, |ui| {
            // what is wrong first; the other way in stays quiet
            if !lost.is_empty() {
                back = ui::go(ui, "Undo2", t.tx("Trazer de volta", "Bring back"), true).clicked();
            }
            if let Some(v) = &new {
                open = if lost.is_empty() { ui::go(ui, "Sparkles", v, true) } else { ui::act(ui, "Sparkles", v, true) }.clicked();
            } else if lost.is_empty() {
                open = ui::act(ui, "Lily", t.tx("Abrir", "Open"), true).clicked();
            }
            // what is wrong has the line for itself
            if lost.is_empty() && ui.available_width() > 560.0 {
                ui.add_space(12.0);
                for (c, name) in areas.iter().rev() {
                    if spot(ui, c, name).clicked() {
                        (open, area) = (true, c);
                    }
                }
            }
        });
        if let Some((ok, m)) = &self.msg {
            ui::notice(ui, if *ok { P.ok } else { P.bad }, m);
        }
        ui.add_space(6.0);
        if back {
            // each of them was applied before, keeps what it had, and none weakens the protection: no question
            self.run(ui.ctx(), t, Act::Change(lost, true), false);
        }
        if open {
            self.msg = None;
            nav::go_to(cx, "darkos", area);
        }
    }

    /// On another Windows: what DarkOS is, in one line, until the person says no.
    fn invite(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        if self.invite.get_or_insert_with(|| dh_core::settings::load(INVITE)).closed {
            return;
        }
        let (mut no, mut site, mut more) = (false, false, false);
        banner(ui, 1.0, "DarkOS", None, t.tx("O Windows 11 leve de quem faz o DarkHub", "The light Windows 11 by the makers of DarkHub"), |ui| {
            no = ui::act(ui, "X", t.tx("Não mostrar", "Do not show"), true).clicked();
            more = ui::act(ui, "Lily", t.tx("Conhecer", "See it"), true).clicked();
            // the page has it too
            site = ui.available_width() > 420.0 && ui::act(ui, "Globe", "Site", true).clicked();
        });
        ui.add_space(6.0);
        if site {
            sys::open_url(SITE);
        }
        if more {
            nav::go_to(cx, "darkos", "");
        }
        if no {
            let i = Invite { closed: true };
            dh_core::settings::save_later(INVITE, &i);
            self.invite = Some(i);
        }
    }

    /// What the threads and the windows of Windows answered.
    fn listen(&mut self, ctx: &Context, t: &I18n) {
        self.hear(t);
        if (!self.asked || self.stale) && !self.job.running() {
            (self.asked, self.stale) = (true, false);
            if matches!(self.state.env, Some(Ok(_))) {
                self.state.open = [true; 8]; // the card of the home page only asked for some
            }
            self.job.start(ctx, read);
        }
        for n in self.job.poll() {
            self.state.hear(n);
        }
        if self.job.died() {
            // whatever did not answer is not coming
            for n in 0..ASKS.len() {
                if std::mem::take(&mut self.state.open[n]) {
                    self.state.errors[n] = Some(String::new());
                }
            }
        }
        if let Some(r) = self.release_job.poll() {
            self.release = Some(r.unwrap_or_else(|()| Err(String::new())));
        }
        if let Some(r) = self.download.poll() {
            match r.unwrap_or_else(|()| Err(String::new())) {
                Ok(p) => {
                    self.msg = Some((true, format!("{} {}", t.tx("ISO baixada e conferida:", "ISO downloaded and checked:"), p.display())));
                    self.official = Some((p.clone(), true));
                    self.iso = Some(p);
                    self.drives = None;
                }
                Err(e) => self.msg = Some((false, crate::explain(t, &e))),
            }
        }
        let drives = self.drives_job.poll();
        if matches!(drives, Some(Err(()))) {
            self.drives = Some(Err(String::new()));
        }
        if let Some(Ok((d, i))) = drives {
            // the chosen drive was unplugged or is another one now
            let gone = |c: &Drive| !d.as_ref().is_ok_and(|l| l.iter().any(|x| x.number == c.number && x.size == c.size && x.name == c.name));
            if self.drive.as_ref().is_some_and(gone) {
                (self.drive, self.erase) = (None, false);
            }
            self.drives = Some(d);
            if self.iso.is_none() {
                self.iso = i.first().cloned();
            }
            self.isos = i;
        }
        match self.pick.poll() {
            Some(Pick::Iso(p)) => self.iso = Some(p),
            // chosen while something else already runs
            Some(Pick::Zip(_)) if self.work.running() => self.msg = Some((false, t.tx("Nada foi exportado: outro trabalho está em andamento. Exporte de novo quando ele terminar.", "Nothing was exported: something else is running. Export again when it ends.").into())),
            Some(Pick::Zip(p)) => self.export(ctx, t, p),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn results_in_words() {
        let t = I18n::new(Lang::Pt);
        let mut p = Page::default();
        p.finished(&t, Done::Changes(Ok(Summary { failed: vec![("a.b".into(), "negado".into())], tamper: true, ..Default::default() })));
        assert!(p.tamper && p.msg.as_ref().is_some_and(|m| !m.0 && m.1.contains("a.b (negado)")));
        p.state.rows = Some(vec![Row { id: "a.b".into(), text: "Modo Jogo".into(), ..Default::default() }]);
        p.finished(&t, Done::Changes(Ok(Summary { failed: vec![("a.b".into(), "negado".into())], ..Default::default() })));
        assert!(p.msg.as_ref().is_some_and(|m| m.1.contains("Modo Jogo (negado)")));
        p.finished(&t, Done::Changes(Ok(Summary::default())));
        assert!(p.msg.as_ref().is_some_and(|m| !m.0), "nothing done is not success");
        p.finished(&t, Done::Text(Err("changed".into())));
        assert_eq!(p.msg.unwrap().1.trim(), t.t("darkos.usb.err.changed"));
    }
    #[test]
    fn the_undo_of_defender_says_what_defender_says() {
        let both = json!({ "results": [{ "id": "a", "ok": true }, { "id": DEFENDER, "ok": true }] });
        assert_eq!(with_defender(both.clone(), Ok(true)), Summary { ok: 1, pending: 1, ..Default::default() });
        assert_eq!(with_defender(both, Err("x".into())), Summary { ok: 1, failed: vec![(DEFENDER.into(), "x".into())], ..Default::default() });
        for one in [json!({ "id": DEFENDER, "ok": false, "error": "no" }), json!({ "results": { "id": DEFENDER, "ok": true } })] {
            assert_eq!(with_defender(one, Ok(false)), Summary { ok: 1, ..Default::default() });
        }
    }
    /// Pictures of a DarkHub without administrator said "55 changes are no longer in effect", all of them in effect.
    #[test]
    fn what_could_not_be_seen_is_not_lost() {
        let r = |id: &str, live| Row { id: id.into(), status: "applied".into(), live, ..Default::default() };
        let mut l = vec![r("a", Some(false)), r("b", Some(true)), r("c", None)];
        assert_eq!(l.iter().filter(|r| r.undone()).count(), 1);
        darkos::doubt(&mut l);
        assert!(l.iter().all(|r| r.in_use() && !r.undone()) && l[1].live == Some(true));
    }
    /// What belongs to an account is in two places: the one in use, and the profile of new ones.
    #[test]
    fn each_change_says_where_it_is_in_effect() {
        let r = |status: &str, live, mine, left| Row { status: status.into(), live, mine, left, fresh: true, ..Default::default() };
        let said = |r: &Row| place(r).map_or("", |p| p.1);
        let here = r("applied", Some(true), Some(true), false);
        assert!(said(&here).is_empty() && here.in_use(), "both: nothing to explain");
        let other = r("applied", Some(true), Some(false), false);
        assert!(said(&other).contains("another choice") && other.in_use() && !other.undone(), "a choice of the person is no loss, and nothing offers to write over it");
        let only = r("applied", Some(false), Some(true), false);
        assert!(said(&only).contains("not in new ones") && only.in_use());
        assert!(r("applied", Some(false), Some(false), false).undone());
        let left = r("reverted", Some(false), Some(true), true);
        assert!(said(&left).contains("still in effect") && status(&left).0 == "live");
        assert!(said(&r("applied", None, None, false)).is_empty(), "not read yet");
    }
    #[test]
    fn the_overview_says_nothing_that_was_not_read() {
        let t = I18n::new(Lang::Pt);
        let mut s = State::default();
        let see = |s: &State| s.tile(&t, FAILS, s.failures().len(), "Tudo certo".into());
        assert_eq!(see(&s), ("...".into(), "Lendo".into()), "before anything answered");
        s.hear(News::Env(Ok(Env { darkos: true, root: PathBuf::new(), cli: PathBuf::new(), version: 1 })));
        assert_eq!(see(&s).0, "...");
        s.hear(News::Answer(FAILS, Err("timeout".into())));
        assert_eq!(see(&s), ("--".into(), "Não foi lido".into()));
        s.hear(News::Answer(FAILS, Ok(json!([]))));
        assert_eq!(see(&s), ("0".into(), "Tudo certo".into()));
        // asked again: the old number stays until the new one comes
        s.open[FAILS] = true;
        assert_eq!(see(&s).0, "0");
        s = State::default();
        s.hear(News::Env(Err("no-module".into())));
        assert_eq!(see(&s).0, "--");
    }
    #[test]
    fn a_change_that_weakens_security_needs_the_box() {
        let t = I18n::new(Lang::Pt);
        let mut p = Page::default();
        let row = |id: &str, security| Row { id: id.into(), text: id.into(), security, status: "notApplied".into(), ..Default::default() };
        let env = Env { darkos: true, root: PathBuf::new(), cli: PathBuf::new(), version: 1 };
        p.state = State { env: Some(Ok(env)), rows: Some(vec![row("a", false), row("b", true)]), ..Default::default() };
        p.ask_change(&t, vec!["a".into(), "b".into()], true);
        assert_eq!(p.ask.as_ref().map(|a| (a.risky.len(), a.accept)), Some((1, false)));
        p.ask_change(&t, vec!["b".into()], false);
        assert_eq!(p.ask.as_ref().map(|a| a.risky.len()), Some(0));
        // many at once: how many of each kind, and that apps go away
        {
            p.state.rows = Some((0..20).map(|n| Row { category: if n < 5 { "appx" } else { "power" }.into(), ..row(&format!("r{n}"), false) }).collect());
        }
        p.ask_change(&t, (0..20).map(|n| format!("r{n}")).collect(), true);
        assert!(p.ask.is_some_and(|a| a.text.contains("Energia: 15") && a.text.contains("5 aplicativos")));
    }
    #[test]
    fn each_answer_fills_its_part_and_the_old_one_stays() {
        let mut s = State::default();
        s.hear(News::Env(Ok(Env { darkos: false, root: PathBuf::new(), cli: PathBuf::new(), version: 1 })));
        s.hear(News::Answer(CATALOG, Ok(json!([{ "id": "a", "category": "gaming", "description": "A" }, { "id": "gone", "description": "[old]" }]))));
        assert!(s.rows.is_none(), "without the record everything would look like not applied");
        s.hear(News::Answer(RECORD, Ok(json!({ "changes": [{ "id": "a", "status": "applied" }] }))));
        assert_eq!(s.rows().iter().map(|r| (r.id.as_str(), r.on(), r.live)).collect::<Vec<_>>(), [("a", true, None)]);
        s.hear(News::Answer(LIVE, Ok(json!([{ "id": "a", "live": false }]))));
        assert_eq!(s.lost(), ["a"]);
        assert!(s.rows()[0].on() && !s.rows()[0].in_use(), "applied by us, and not in effect");
        // asked again and refused: what was known stays, with the reason beside it
        s.hear(News::Answer(CATALOG, Err("x".into())));
        assert!(s.rows().len() == 1 && s.errors[CATALOG].as_deref() == Some("x") && !s.open[CATALOG] && s.open[APPS]);
        // the record that cannot be read is not an empty record
        let mut u = State::default();
        u.hear(News::Answer(CATALOG, Ok(json!([{ "id": "a", "category": "gaming", "description": "A" }]))));
        u.hear(News::Answer(RECORD, Err("x".into())));
        assert!(u.rows.is_none() && u.unread().is_some_and(|e| e == "x"));
        // without the module nothing is waited for
        s.hear(News::Env(Err("no-module".into())));
        assert!(!s.open.iter().any(|o| *o));
    }
    #[test]
    fn a_removed_app_has_the_name_people_know() {
        let cat: Value = serde_json::from_str(std::fs::read_to_string(sys::bundled("electron/services/darkos/policy/catalog.json").unwrap()).unwrap().trim_start_matches('\u{feff}')).unwrap();
        let t = I18n::new(dh_core::i18n::Lang::Pt);
        let raw: Vec<_> = crate::list(&cat).iter().filter(|c| c["component"] == "appx").map(|c| crate::text(&c["apply"], "packageName").to_string()).filter(|p| app_name(&t, p) == p).collect();
        assert!(raw.is_empty(), "{raw:?}");
    }
    #[test]
    fn versions_are_compared_as_numbers() {
        assert!(older("1.0.0", "1.1.0") && older("1.9.0", "1.10.0") && !older("1.1.0", "1.1.0") && !older("", "1.1.0"));
    }
    #[test]
    fn an_older_darkos_is_offered_the_update() {
        let t = I18n::new(Lang::Pt);
        let mut p = Page::default();
        p.state.hear(News::Answer(UPDATE, Ok(json!({ "available": true, "from": "1.0.0", "to": "1.1.0", "undo": ["a", "b"], "add": "c" }))));
        assert_eq!(p.state.update(), Some("1.1.0"));
        p.ask_update(&t, "1.1.0");
        assert!(p.ask.is_some_and(|a| a.text.contains("2 ajustes") && a.text.contains("1 ajustes novos") && matches!(a.act, Act::Update(_))));
        for no in [json!({ "available": false, "to": "1.1.0" }), Value::Null] {
            p.state.hear(News::Answer(UPDATE, Ok(no)));
            assert!(p.state.update().is_none());
        }
    }
    #[test]
    fn ids_are_checked_before_powershell() {
        let env = Env { darkos: true, root: PathBuf::new(), cli: PathBuf::new(), version: 1 };
        let l = crate::Live { ctx: Context::default(), text: Default::default(), stop: Default::default() };
        for bad in ["a b", "a;b", ""] {
            let ids: Vec<String> = if bad.is_empty() { vec![] } else { vec![bad.into()] };
            assert_eq!(change(&env, &ids, true, false, &l).unwrap_err(), "invalid id");
        }
    }
}
