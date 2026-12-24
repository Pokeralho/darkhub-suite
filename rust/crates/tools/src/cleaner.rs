//! Deep clean, driven by the same engine as DarkHub.Cleaner.exe, linked in. Simulates first; deleting asks again.
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, proc, settings, sys, web};
use eframe::egui::{self, Align, Layout, RichText, Ui};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

const WINAPP2_URL: &str = "https://content.thewebatom.net/files/winapp2.ini";
const WINAPP2_MAX: u64 = 16 << 20;
const BROWSERS: [(&str, &str); 5] = [("chrome", "Chrome"), ("edge", "Edge"), ("brave", "Brave"), ("firefox", "Firefox"), ("zen", "Zen")];

#[derive(Default, Clone, Copy, PartialEq)]
enum Tab {
    #[default]
    Files,
    Browsers,
    Registry,
    Defs,
}

/// Own items that Windows only hands over whole to an administrator.
const WINDOWS: [&str; 4] = ["dh:windows-temp", "dh:wu-download", "dh:windows-logs", "dh:crash-dumps"];

/// What the answer that is coming belongs to.
#[derive(Default, Clone, Copy, PartialEq)]
enum Doing {
    #[default]
    Targets,
    Scan,
    Clean,
    Browsers,
    Vacuum,
    RegScan,
    RegClean,
    Restore,
    Defs,
}

/// Our own files: read at the end of every job, never while drawing.
#[derive(Default, Clone)]
struct Local {
    /// Name, date, and whether it holds entries of the whole PC.
    backups: Vec<(String, String, bool)>,
    /// Version, entries and date of winapp2.ini.
    defs: Option<(String, usize, String)>,
    /// The Electron edition has one we could copy.
    theirs: bool,
}

pub struct Page {
    dir: PathBuf,
    electron: PathBuf,
    /// Only the tests fill it: `--test-root <folder>`.
    extra: Vec<String>,
    tab: Tab,
    job: Job<(Value, Local)>,
    doing: Doing,
    watch: Arc<cleaner_core::Watch>,
    local: Local,
    error: Option<String>,
    said: Option<String>,
    targets: Option<Vec<Value>>,
    stats: Value,
    filter: String,
    open: Option<String>,
    chosen: BTreeSet<String>,
    shred: u32,
    /// Simulation of exactly the current selection; any change of selection drops it.
    plan: Option<Value>,
    done: Option<Value>,
    confirm: Option<Doing>,
    browsers: BTreeSet<&'static str>,
    dbs: Option<Value>,
    findings: Option<Vec<Value>>,
    remove: BTreeSet<String>,
    restore: String,
}
impl Default for Page {
    fn default() -> Self {
        Self::at(settings::data_dir().join("cleaner"), settings::electron_dir().join("cleaner"), vec![])
    }
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn n(v: &Value, k: &str) -> f64 {
    v[k].as_f64().unwrap_or(0.0)
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn fail(e: impl ToString) -> Value {
    json!({ "ok": false, "error": e.to_string() })
}
fn call(args: &[&str], extra: &[String], watch: &cleaner_core::Watch) -> Value {
    let a: Vec<String> = args.iter().map(|s| s.to_string()).chain(extra.iter().cloned()).collect();
    cleaner_core::execute_watched(&a, watch).1
}

/// Runs the engine with the ids in a private temporary file, which is removed afterwards.
fn with_ids(args: &[&str], ids: &BTreeSet<String>, extra: &[String], watch: &cleaner_core::Watch) -> Value {
    let mut salt = [0u8; 8];
    if getrandom::fill(&mut salt).is_err() {
        return fail("random");
    }
    let file = std::env::temp_dir().join(format!("dh-cleaner-{:016x}.json", u64::from_le_bytes(salt)));
    if let Err(e) = std::fs::write(&file, serde_json::to_vec(ids).unwrap_or_default()) {
        return fail(e);
    }
    let r = call(&[args, &["--ids-file", &file.to_string_lossy()]].concat(), extra, watch);
    let _ = std::fs::remove_file(file);
    r
}

/// winapp2.ini comes from the internet: version and entries when it looks like the real thing. It is data, never run.
fn check_defs(b: &[u8], t: &I18n) -> Result<(String, usize), String> {
    if b.len() < 1024 || b.len() as u64 > WINAPP2_MAX || b.contains(&0) {
        return Err(t.tx("O arquivo não é um winapp2.ini (tamanho ou conteúdo inesperado).", "The file is not a winapp2.ini (unexpected size or content).").into());
    }
    let s = String::from_utf8_lossy(b);
    let head: String = s.trim_start_matches('\u{feff}').chars().take(4096).collect::<String>().to_lowercase();
    let version = head.lines().find_map(|l| l.strip_prefix(';')?.trim_start().strip_prefix("version:").map(|v| v.trim().to_string())).filter(|v| !v.is_empty());
    let entries = s.lines().map(str::trim_end).filter(|l| l.starts_with('[') && l.ends_with(']') && l.len() > 2).count();
    match version {
        Some(v) if entries >= 100 && !head.contains("<html") && !head.contains("<script") => Ok((v, entries)),
        _ => Err(t.tx("O arquivo recebido não parece um winapp2.ini completo.", "The file received does not look like a complete winapp2.ini.").into()),
    }
}

/// Puts a checked file in place, keeping the previous one as `.bak`.
fn install_defs(from: &Path, dir: &Path, t: &I18n) -> Result<(), String> {
    if std::fs::metadata(from).map_err(|e| e.to_string())?.len() > WINAPP2_MAX {
        return Err("> 16 MB".into());
    }
    let b = std::fs::read(from).map_err(|e| e.to_string())?;
    check_defs(&b, t)?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let to = dir.join("winapp2.ini");
    if to.exists() {
        std::fs::copy(&to, dir.join("winapp2.ini.bak")).map_err(|e| e.to_string())?;
    }
    settings::write_atomic(&to, &b).map_err(|e| e.to_string())
}

/// Windows shows one single App Paths key in both the 64-bit and the 32-bit place. The engine looks at it again as
/// 32-bit, where System32 means SysWOW64: every entry comes twice and good 64-bit programs seem to be missing.
fn mirrored(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    k.contains("\\wow6432node\\") && k.contains("\\app paths\\")
}

fn backup_name(s: &str) -> bool {
    s.len() < 100 && s.strip_suffix(".reg").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)))
}

/// A .reg file (UTF-16) with keys of the whole PC, which only an administrator can put back.
fn whole_pc(reg: &[u8]) -> bool {
    let want: Vec<u8> = "[HKEY_LOCAL_MACHINE".encode_utf16().flat_map(u16::to_le_bytes).collect();
    reg.windows(want.len()).any(|w| w == want)
}

fn read_local(dir: &Path, electron: &Path) -> Local {
    let date = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).map(|d| chrono::DateTime::<chrono::Local>::from(d).format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default();
    let mut backups: Vec<(String, String, bool)> = std::fs::read_dir(dir.join("backups")).into_iter().flatten().flatten().filter(|e| backup_name(&e.file_name().to_string_lossy())).map(|e| (e.file_name().to_string_lossy().into_owned(), date(&e.path()), std::fs::read(e.path()).is_ok_and(|b| whole_pc(&b)))).collect();
    backups.sort_by(|a, b| b.cmp(a)); // the name starts with the date
    let ini = dir.join("winapp2.ini");
    let defs = std::fs::read(&ini).ok().and_then(|b| check_defs(&b, &I18n::new(dh_core::i18n::Lang::En)).ok()).map(|(v, n)| (v, n, date(&ini)));
    Local { backups, defs, theirs: electron.join("winapp2.ini").exists() }
}

fn name(t: &I18n, x: &Value) -> String {
    label(t, x, "").unwrap_or_else(|| text(x, "name").into())
}
/// The texts of our own items are in the catalogue; the ones of winapp2 come with it.
fn label(t: &I18n, x: &Value, end: &str) -> Option<String> {
    let key = format!("cleaner.builtin.{}{end}", text(x, "id").strip_prefix("dh:")?);
    let s = t.t(&key);
    (s != key).then(|| s.into())
}
/// `found`: the item in the simulation, which may have met cookies or history that the rule does not name.
fn warning(t: &I18n, x: &Value, found: Option<&Value>) -> Option<String> {
    if x["personal"] == true || found.is_some_and(|f| n(f, "personal") > 0.0) {
        return Some(t.tx("apaga cookies, histórico ou sessões. Você pode sair das suas contas e perder as abas abertas.", "deletes cookies, history or sessions. You may be signed out of your accounts and lose your open tabs.").into());
    }
    let w = text(x, "warning");
    (!w.is_empty()).then(|| label(t, x, ".warn").unwrap_or_else(|| w.into()))
}
/// Nothing to warn about, as far as the rule tells.
fn harmless(x: &Value) -> bool {
    text(x, "warning").is_empty() && x["personal"] != true
}

impl Page {
    fn at(dir: PathBuf, electron: PathBuf, extra: Vec<String>) -> Self {
        Self {
            dir, electron, extra, tab: Tab::Files, job: Job::default(), doing: Doing::Targets, watch: Arc::default(), local: Local::default(), error: None, said: None, targets: None, stats: Value::Null, filter: String::new(), open: None, chosen: BTreeSet::new(),
            shred: 0, plan: None, done: None, confirm: None, browsers: BROWSERS.iter().map(|b| b.0).collect(), dbs: None, findings: None, remove: BTreeSet::new(), restore: String::new(),
        }
    }

    fn go(&mut self, ctx: &egui::Context, doing: Doing, work: impl FnOnce(&Path) -> Value + Send + 'static) {
        self.doing = doing;
        self.error = None;
        self.said = None;
        self.watch = Arc::default();
        let (dir, electron) = (self.dir.clone(), self.electron.clone());
        let cut = match doing {
            Doing::Clean => Some(proc::Busy::new("a limpeza de arquivos", "the file cleanup")),
            Doing::Vacuum => Some(proc::Busy::new("a compactação dos dados dos navegadores", "the compacting of browser data")),
            Doing::RegClean | Doing::Restore => Some(proc::Busy::new("uma mudança no registro", "a registry change")),
            _ => None,
        };
        self.job.start(ctx, move || {
            let _cut = cut;
            let v = work(&dir);
            (v, read_local(&dir, &electron))
        });
    }

    fn load(&mut self, ctx: &egui::Context) {
        let extra = self.extra.clone();
        self.go(ctx, Doing::Targets, move |d| call(&["targets"], &[extra, defs_args(d)].concat(), &Default::default()));
    }

    fn clean(&mut self, ctx: &egui::Context, apply: bool) {
        let (ids, extra, shred) = (self.chosen.clone(), self.extra.clone(), self.shred.to_string());
        self.done = None;
        // only what was there when the user looked
        let at = self.plan.as_ref().map_or(0.0, |p| n(p, "at")).to_string();
        let watch: Arc<cleaner_core::Watch> = Arc::default();
        let seen = watch.clone();
        self.go(ctx, if apply { Doing::Clean } else { Doing::Scan }, move |d| {
            let mut a = vec!["clean", "--sample", "40"];
            if apply {
                a.extend(["--apply", "--before", &at]);
                if shred != "0" {
                    a.extend(["--shred", &shred]);
                }
            }
            with_ids(&a, &ids, &[extra, defs_args(d)].concat(), &watch)
        });
        self.watch = seen;
    }

    fn vacuum(&mut self, ctx: &egui::Context, apply: bool) {
        let (which, extra) = (self.browsers.iter().copied().collect::<Vec<_>>().join(","), self.extra.clone());
        self.go(ctx, if apply { Doing::Vacuum } else { Doing::Browsers }, move |_| {
            let mut a = vec!["browsers", "--browser", &which];
            if apply {
                a.push("--apply");
            }
            call(&a, &extra, &Default::default())
        });
    }

    fn reg_scan(&mut self, ctx: &egui::Context) {
        let extra = self.extra.clone();
        self.go(ctx, Doing::RegScan, move |_| call(&["reg-scan"], &extra, &Default::default()));
    }

    fn reg_clean(&mut self, ctx: &egui::Context) {
        let (ids, extra) = (self.remove.clone(), self.extra.clone());
        self.go(ctx, Doing::RegClean, move |d| {
            // in the user's own folder: in a shared one, another account could plant a file for us to import as administrator
            let dir = d.join("backups");
            if let Err(e) = std::fs::create_dir_all(&dir) {
                return fail(e);
            }
            let file = dir.join(format!("registro-{}.reg", chrono::Local::now().format("%Y-%m-%dT%H-%M-%S-%3f")));
            with_ids(&["reg-clean", "--apply", "--backup", &file.to_string_lossy()], &ids, &extra, &Default::default())
        });
    }

    fn receive(&mut self, ctx: &egui::Context, t: &I18n) {
        let Some(r) = self.job.poll() else { return };
        let v = match r {
            Ok((v, local)) => {
                self.local = local;
                v
            }
            Err(()) => fail(t.tx("O motor parou no meio.", "The engine stopped halfway.")),
        };
        if v["ok"] != true {
            let key = match self.doing {
                Doing::Targets => "cleaner.loadFail",
                Doing::Scan | Doing::Browsers => "cleaner.scanFail",
                Doing::Clean => "cleaner.cleanFail",
                Doing::RegScan => "cleaner.regFail",
                _ => "cleaner.vacuumFail",
            };
            self.error = Some(format!("{} {}", t.t(key), text(&v, "error").trim()));
            return;
        }
        match self.doing {
            Doing::Targets => {
                let all = list(&v["targets"]).to_vec();
                // items with a warning (Recycle Bin...) or from the downloaded list are never chosen for the user
                self.chosen = all.iter().filter(|x| text(x, "source") == "builtin" && harmless(x)).map(|x| text(x, "id").to_string()).collect();
                self.stats = v["stats"].clone();
                self.targets = Some(all);
                self.plan = None;
            }
            Doing::Scan => self.plan = (v["cancelled"] != true).then_some(v),
            Doing::Clean => {
                self.done = Some(v);
                self.plan = None;
            }
            Doing::Browsers | Doing::Vacuum => self.dbs = Some(v),
            Doing::RegScan => {
                let found: Vec<Value> = list(&v["findings"]).iter().filter(|f| !mirrored(text(f, "key"))).cloned().collect();
                self.remove = found.iter().filter(|f| sys::elevated() || text(f, "hive") != "HKLM").map(|f| text(f, "id").to_string()).collect();
                self.findings = Some(found);
            }
            Doing::RegClean => {
                let failed = list(&v["failed"]);
                self.said = Some(format!("{} {} {}", t.num(n(&v, "removed"), 0), t.t("cleaner.regRemoved"), text(&v, "backup")));
                if !failed.is_empty() {
                    self.error = Some(format!("{} {}: {}", failed.len(), t.tx("não saíram", "were not removed"), text(&failed[0], "error")));
                }
                let gone: Vec<&str> = list(&v["removed_ids"]).iter().filter_map(Value::as_str).collect();
                if let Some(f) = &mut self.findings {
                    f.retain(|x| !gone.contains(&text(x, "id")));
                }
                self.remove.retain(|x| !gone.contains(&x.as_str()));
            }
            Doing::Restore => {
                self.findings = None;
                self.said = Some(t.t("cleaner.restored").into());
            }
            Doing::Defs => {
                self.load(ctx); // clears `said`
                self.said = v["say"].as_str().map(Into::into);
            }
        }
    }

    fn files(&mut self, ui: &mut Ui, t: &I18n) {
        let busy = self.job.running();
        let Some(all) = &self.targets else {
            if !busy && ui::button(ui, t.t("cleaner.reload"), true).clicked() {
                self.load(ui.ctx());
            }
            return;
        };
        let mut reload = false;
        ui.horizontal(|ui| {
            let l = ui.label(t.t("cleaner.filter"));
            ui.add(egui::TextEdit::singleline(&mut self.filter).desired_width(260.0).margin(8)).labelled_by(l.id);
            reload = ui::button(ui, t.t("cleaner.reload"), !busy).clicked();
            if self.local.defs.is_some() {
                ui::help(ui, &format!("{} {}, {} {}", t.num(n(&self.stats, "winapp2_detected"), 0), t.t("cleaner.w2detected"), t.num(n(&self.stats, "rejected_rules"), 0), t.t("cleaner.rejectedRules")));
            } else {
                ui::help(ui, t.t("cleaner.w2none"));
            }
        });
        let want = dh_core::nav::plain(self.filter.trim());
        let mut groups: BTreeMap<(bool, &str), Vec<&Value>> = BTreeMap::new();
        for x in all.iter().filter(|x| want.is_empty() || dh_core::nav::plain(&name(t, x)).contains(&want)) {
            let own = text(x, "source") == "builtin";
            groups.entry((!own, if own { t.t("cleaner.builtin") } else { text(x, "category") })).or_default().push(x);
        }
        let found: BTreeMap<&str, &Value> = self.plan.iter().flat_map(|p| list(&p["targets"])).map(|r| (text(r, "id"), r)).collect();
        let before = self.chosen.clone();
        ui.add_enabled_ui(!busy, |ui| {
            for ((third, group), items) in groups {
                let on = items.iter().filter(|x| self.chosen.contains(text(x, "id"))).count();
                dh_core::ui::fold(format!("{group} ({on}/{})", items.len())).id_salt(group).default_open(!third).open((!want.is_empty()).then_some(true)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if dh_core::ui::small(ui, t.tx("Marcar todos", "Select all")).clicked() {
                            // the ones with a warning are for the user to tick one by one
                            self.chosen.extend(items.iter().filter(|x| harmless(x)).map(|x| text(x, "id").to_string()));
                        }
                        if dh_core::ui::small(ui, t.tx("Desmarcar", "Clear")).clicked() {
                            items.iter().for_each(|x| _ = self.chosen.remove(text(x, "id")));
                        }
                    });
                    for x in items {
                        Self::target(ui, t, x, found.get(text(x, "id")).copied(), &mut self.chosen, &mut self.open);
                    }
                });
            }
        });
        if self.chosen != before {
            self.plan = None;
            self.done = None;
        }
        if reload {
            return self.load(ui.ctx());
        }
        if WINDOWS.iter().any(|w| self.chosen.contains(*w)) && !sys::elevated() {
            ui::help(ui, t.tx("Sem administrador, parte dos itens do Windows marcados não aparece na análise nem é apagada. O resto funciona normalmente.", "Without administrator, part of the ticked Windows items neither shows in the analysis nor is deleted. Everything else works."));
            ui::admin_gate(ui, t, "cleaner");
        }
        let total = self.plan.as_ref().map(|p| (n(&p["total"], "bytes"), n(&p["total"], "files"), n(&p["total"], "protected"), n(&p["total"], "links")));
        ui.horizontal(|ui| {
            if ui::primary(ui, t.t("cleaner.analyze"), !busy && !self.chosen.is_empty()).clicked() {
                self.clean(ui.ctx(), false);
            }
            if ui::danger(ui, t.t("cleaner.clean"), !busy && total.is_some_and(|x| x.1 > 0.0)).clicked() {
                self.confirm = Some(Doing::Clean);
            }
            if busy {
                // the buttons are at the end of a long list, away from the sign at the top
                dh_core::ui::spinner(ui);
                if matches!(self.doing, Doing::Clean | Doing::Scan) {
                    let (w, clean) = (&self.watch, self.doing == Doing::Clean);
                    ui.ctx().request_repaint_after(Duration::from_millis(200));
                    ui.label(format!("{} {} {}, {}", if clean { t.tx("Limpando:", "Cleaning:") } else { t.tx("Analisando:", "Analysing:") }, t.num(w.files.load(Relaxed) as f64, 0), t.tx("arquivos", "files"), t.bytes(w.bytes.load(Relaxed) as f64)));
                    if w.cancel.load(Relaxed) {
                        ui::help(ui, t.tx("Parando depois do arquivo atual...", "Stopping after the current file..."));
                    } else if ui::button(ui, t.tx("Parar", "Stop"), true).clicked() {
                        w.cancel.store(true, Relaxed);
                    }
                }
            } else if let Some((b, f, ..)) = total {
                ui.label(format!("{} {} {} {}", t.bytes(b), t.tx("em", "in"), t.num(f, 0), t.tx("arquivos", "files")));
            } else if self.done.is_none() {
                ui::help(ui, t.t("cleaner.analyzeFirst"));
            }
        });
        let recent = self.plan.as_ref().or(self.done.as_ref()).map_or(0.0, |p| n(&p["total"], "recent"));
        if recent > 0.0 {
            ui::help(ui, &format!("{}: {}.", t.tx("Arquivos recentes mantidos (temporários de menos de 24 horas ou mudados depois da análise)", "Recent files kept (temporary ones under 24 hours old, or changed after the analysis)"), t.num(recent, 0)));
        }
        for e in self.plan.iter().chain(&self.done).flat_map(|p| list(&p["targets"])).filter(|x| !text(x, "error").is_empty()) {
            ui::notice(ui, P.warn, &format!("{}: {}", name(t, e), text(e, "error")));
        }
        if let Some((.., kept, links)) = total.filter(|x| x.2 + x.3 > 0.0) {
            ui::help(ui, &format!("{}: {}. {}: {}.", t.t("cleaner.protected"), t.num(kept, 0), t.t("cleaner.links"), t.num(links, 0)));
        }
        dh_core::ui::fold(t.t("cleaner.shred")).show(ui, |ui| {
            for (n, k) in [(0, "cleaner.shred.off"), (1, "cleaner.shred.1"), (3, "cleaner.shred.3"), (7, "cleaner.shred.7")] {
                dh_core::ui::radio(ui, &mut self.shred, n, t.t(k));
            }
            ui::help(ui, t.t("cleaner.shredNote"));
        });
        if let Some(d) = &self.done {
            let left = n(&d["total"], "locked") + n(&d["total"], "denied") + list(&d["targets"]).iter().filter(|x| text(x, "id") == "dh:recycle-bin").map(|x| n(x, "locked")).sum::<f64>();
            let none = n(&d["total"], "files") == 0.0;
            if d["cancelled"] == true {
                ui::notice(ui, P.warn, t.tx("Limpeza interrompida: o que falta continua no disco.", "Cleanup stopped: what was left is still on the disk."));
            }
            ui::notice(ui, if none { P.warn } else { P.ok }, &format!("{} {} ({} {})", t.bytes(n(&d["total"], "bytes")), t.tx("liberados.", "freed."), t.num(n(&d["total"], "files"), 0), t.t("cleaner.doneFiles")));
            if left > 0.0 {
                ui::help(ui, &format!("{} {}", t.num(left, 0), t.t("cleaner.inUse")));
            }
        }
        if self.confirm == Some(Doing::Clean) {
            let (b, f, ..) = total.unwrap_or_default();
            let mut s = format!("{} {} ({}). {}", t.num(f, 0), t.tx("arquivos serão apagados", "files will be deleted"), t.bytes(b), t.t("cleaner.confirmWarn"));
            for x in self.targets.iter().flatten().filter(|x| self.chosen.contains(text(x, "id"))) {
                if let Some(w) = warning(t, x, self.plan.iter().flat_map(|p| list(&p["targets"])).find(|r| r["id"] == x["id"])) {
                    s += &format!("\n\n{}: {w}", name(t, x));
                }
            }
            if let Some(yes) = ui::confirm(ui.ctx(), t, "clean-confirm", t.tx("Apagar de vez?", "Delete for good?"), &s, t.tx("Apagar", "Delete")) {
                self.confirm = None;
                if yes {
                    self.clean(ui.ctx(), true);
                }
            }
        }
    }

    fn target(ui: &mut Ui, t: &I18n, x: &Value, found: Option<&Value>, chosen: &mut BTreeSet<String>, open: &mut Option<String>) {
        let id = text(x, "id");
        let mut on = chosen.contains(id);
        ui.horizontal(|ui| {
            if dh_core::ui::check(ui, &mut on, name(t, x)).changed() {
                if on { chosen.insert(id.into()); } else { chosen.remove(id); }
            }
            if let Some(w) = warning(t, x, found) {
                ui::icon(ui, "AlertTriangle", 14.0, P.warn).on_hover_text(w);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let is_open = open.as_deref() == Some(id);
                if dh_core::ui::pick(ui, is_open, RichText::new(t.tx("Detalhes", "Details")).size(12.0)).clicked() {
                    *open = (!is_open).then(|| id.into());
                }
                if let Some(r) = found {
                    ui.label(RichText::new(t.bytes(n(r, "bytes"))).font(theme::mono(12.0)).color(P.strong));
                    ui.label(RichText::new(format!("{} {}", t.num(n(r, "files"), 0), t.tx("arquivos", "files"))).size(12.0).color(P.muted));
                }
            });
        });
        if open.as_deref() != Some(id) {
            return;
        }
        let line = |ui: &mut Ui, s: String, c| _ = ui.add(egui::Label::new(RichText::new(s).font(theme::mono(11.5)).color(c)).wrap());
        ui.indent(id, |ui| {
            for r in list(&x["rules"]) {
                let p: Vec<&str> = list(&r["patterns"]).iter().filter_map(Value::as_str).collect();
                line(ui, format!("{}\\{} {}", text(r, "dir"), p.join(";"), if r["recurse"] == true { t.t("cleaner.recurse") } else { "" }), P.soft);
            }
            for r in list(&x["rejected"]) {
                line(ui, format!("{}: {} ({})", t.t("cleaner.refused"), text(r, "rule"), text(r, "reason")), P.warn);
            }
            let sample = found.map_or(&[][..], |r| list(&r["sample"]));
            if !sample.is_empty() {
                ui.label(t.t("cleaner.sample"));
                sample.iter().filter_map(Value::as_str).for_each(|s| line(ui, s.into(), P.muted));
            }
        });
    }

    fn browser_tab(&mut self, ui: &mut Ui, t: &I18n) {
        let busy = self.job.running();
        ui::card(ui, |ui| {
            ui::help(ui, t.t("cleaner.vacuumHelp"));
            ui.horizontal(|ui| {
                for (id, name) in BROWSERS {
                    let mut on = self.browsers.contains(id);
                    if dh_core::ui::check(ui, &mut on, name).changed() {
                        if on { self.browsers.insert(id); } else { self.browsers.remove(id); }
                        self.dbs = None;
                    }
                }
            });
            ui.horizontal(|ui| {
                if ui::primary(ui, t.t("cleaner.analyze"), !busy && !self.browsers.is_empty()).clicked() {
                    self.vacuum(ui.ctx(), false);
                }
                if ui::button(ui, t.t("cleaner.vacuum"), !busy && self.dbs.as_ref().is_some_and(|d| n(&d["total"], "reclaimable") > 0.0)).clicked() {
                    self.confirm = Some(Doing::Vacuum);
                }
            });
        });
        if let Some(d) = &self.dbs {
            let rows = list(&d["databases"]);
            if rows.is_empty() {
                ui::help(ui, t.t("cleaner.noDbs"));
            } else {
                let real = d["dry_run"] == false;
                let total = &d["total"];
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 28.0;
                    ui::stat(ui, t.t("cleaner.dbs"), &format!("{} ({})", t.num(n(total, "count"), 0), t.bytes(n(total, "bytes"))), P.strong);
                    let (k, v) = if real { ("cleaner.saved", "saved") } else { ("cleaner.reclaimable", "reclaimable") };
                    ui::stat(ui, t.t(k), &t.bytes(n(total, v)), P.strong);
                    ui::stat(ui, t.t("cleaner.inUseCount"), &t.num(n(total, "in_use"), 0), P.strong);
                });
                egui::ScrollArea::both().max_height(420.0).show(ui, |ui| {
                    egui::Grid::new("dbs").num_columns(5).striped(true).spacing([20.0, 6.0]).show(ui, |ui| {
                        for k in ["cleaner.browser", "cleaner.db", "cleaner.size", "cleaner.free", "cleaner.status"] {
                            ui.label(RichText::new(t.t(k)).size(12.0).color(P.muted));
                        }
                        ui.end_row();
                        for r in rows {
                            ui.label(format!("{} ({})", BROWSERS.iter().find(|b| b.0 == text(r, "browser")).map_or(text(r, "browser"), |b| b.1), text(r, "profile")));
                            ui.label(Path::new(text(r, "path")).file_name().unwrap_or_default().to_string_lossy()).on_hover_text(text(r, "path"));
                            ui.label(t.bytes(n(r, "bytes")));
                            ui.label(t.bytes(n(r, if real { "saved" } else { "reclaimable" })));
                            let (k, c) = match text(r, "status") { "ok" => ("ok", P.soft), "vacuumed" => ("vacuumed", P.ok), "in_use" => ("inUse", P.warn), "corrupt" => ("corrupt", P.bad), _ => ("error", P.bad) };
                            ui.label(RichText::new(t.t(&format!("cleaner.db.{k}"))).color(c)).on_hover_text(text(r, "error"));
                            ui.end_row();
                        }
                    });
                });
            }
        }
        if self.confirm == Some(Doing::Vacuum) && let Some(yes) = ui::confirm(ui.ctx(), t, "vacuum", t.t("cleaner.vacuumTitle"), t.t("cleaner.vacuumWarn"), t.t("cleaner.vacuum")) {
            self.confirm = None;
            if yes {
                self.vacuum(ui.ctx(), true);
            }
        }
    }

    fn registry(&mut self, ui: &mut Ui, t: &I18n) {
        let busy = self.job.running();
        // whole-PC entries are out of reach without administrator
        let admin = self.findings.iter().flatten().any(|f| text(f, "hive") == "HKLM") || self.local.backups.iter().any(|b| b.2);
        let admin = admin && !ui::admin_gate(ui, t, "cleaner");
        ui::card(ui, |ui| {
            ui::help(ui, t.t("cleaner.regHelp"));
            ui.horizontal(|ui| {
                if ui::primary(ui, t.t("cleaner.regScan"), !busy).clicked() {
                    self.reg_scan(ui.ctx());
                }
                if ui::danger(ui, t.t("cleaner.regClean"), !busy && !self.remove.is_empty()).clicked() {
                    self.confirm = Some(Doing::RegClean);
                }
                if let Some(f) = &self.findings {
                    ui.label(if f.is_empty() { t.t("cleaner.regClean.none").into() } else { format!("{} {}, {} {}", f.len(), t.t("cleaner.findings"), self.remove.len(), t.t("cleaner.selected")) });
                }
            });
            for f in self.findings.iter().flatten() {
                let id = text(f, "id");
                let kind = match text(f, "kind") { "shared_dll" => "shared", "app_path" => "appPath", "run" => "run", "startup_approved" => "approved", _ => "folder" };
                let mut on = self.remove.contains(id);
                let own = f["value"].as_str().filter(|v| !v.is_empty()).unwrap_or(text(f, "key").rsplit('\\').next().unwrap_or(""));
                let mine = !(admin && text(f, "hive") == "HKLM");
                if ui.add_enabled(mine, dh_core::ui::Check::new(&mut on, format!("{own}: {}", t.t(&format!("cleaner.kind.{kind}"))))).changed() {
                    if on { self.remove.insert(id.into()); } else { self.remove.remove(id); }
                }
                ui.indent(id, |ui| ui.add(egui::Label::new(RichText::new(format!("{}\\{}\n{}: {}", text(f, "hive"), text(f, "key"), t.t("cleaner.missing"), text(f, "missing"))).font(theme::mono(11.5)).color(P.muted)).wrap()));
            }
        });
        ui::section(ui, t.t("cleaner.backups"));
        ui::card(ui, |ui| {
            if self.local.backups.is_empty() {
                ui::help(ui, t.t("cleaner.noBackups"));
                return;
            }
            if ui::button(ui, t.t("cleaner.openFolder"), true).clicked() {
                sys::open_path(&self.dir.join("backups"));
            }
            for (f, date, whole) in &self.local.backups {
                ui.horizontal(|ui| {
                    if ui.add_enabled(!busy && !(*whole && admin), egui::Button::new(t.t("cleaner.restore")).small()).on_disabled_hover_text(if busy { "" } else { t.tx("Este backup tem entradas do PC inteiro: reabra o DarkHub como administrador para restaurar.", "This backup holds entries of the whole PC: reopen DarkHub as administrator to restore it.") }).clicked() {
                        self.restore = f.clone();
                        self.confirm = Some(Doing::Restore);
                    }
                    ui.label(RichText::new(f).font(theme::mono(12.0)));
                    ui.label(RichText::new(date).color(P.muted));
                });
            }
        });
        if self.confirm == Some(Doing::RegClean) {
            let s = format!("{} {}. {}", self.remove.len(), t.t("cleaner.selected"), t.t("cleaner.regConfirmWarn"));
            if let Some(yes) = ui::confirm(ui.ctx(), t, "reg-clean", t.t("cleaner.regConfirmTitle"), &s, t.t("cleaner.regConfirmAction")) {
                self.confirm = None;
                if yes {
                    self.reg_clean(ui.ctx());
                }
            }
        }
        if self.confirm == Some(Doing::Restore) {
            let s = format!("{} {}", self.restore, t.tx("volta para o registro como estava antes da limpeza.", "goes back into the registry as it was before the cleanup."));
            if let Some(yes) = ui::confirm(ui.ctx(), t, "reg-restore", t.tx("Restaurar este backup?", "Restore this backup?"), &s, t.t("cleaner.restore")) {
                self.confirm = None;
                if yes && backup_name(&self.restore) {
                    let name = self.restore.clone();
                    self.go(ui.ctx(), Doing::Restore, move |d| {
                        let mut c = proc::hidden(sys_exe("reg.exe"));
                        c.arg("import").arg(d.join("backups").join(name));
                        proc::output(c, Duration::from_secs(60)).map_or_else(fail, |_| json!({ "ok": true }))
                    });
                }
            }
        }
    }

    fn defs(&mut self, ui: &mut Ui, t: &I18n) {
        let busy = self.job.running();
        ui::card(ui, |ui| {
            ui::help(ui, t.t("cleaner.defs.help"));
            match &self.local.defs {
                Some((v, n, date)) => ui::facts(ui, "defs", &[(t.t("cleaner.defs.version").into(), v.clone()), (t.t("cleaner.defs.entries").into(), t.num(*n as f64, 0)), (t.t("cleaner.defs.date").into(), date.clone()), (t.t("cleaner.defs.source").into(), WINAPP2_URL.into())]),
                None => _ = ui::help(ui, t.t("cleaner.defs.none")),
            }
            ui.horizontal(|ui| {
                if ui::primary(ui, t.t("cleaner.defs.update"), !busy).clicked() {
                    let t = I18n::new(t.lang);
                    self.go(ui.ctx(), Doing::Defs, move |d| {
                        let new = d.join("winapp2.download");
                        let r = web::download(WINAPP2_URL, &new, None, WINAPP2_MAX, &false.into(), |_, _| {}).and_then(|()| install_defs(&new, d, &t));
                        let _ = std::fs::remove_file(&new);
                        r.map_or_else(fail, |()| json!({ "ok": true, "say": t.t("cleaner.defs.updated") }))
                    });
                }
                if self.local.defs.is_none() && self.local.theirs && ui::button(ui, t.tx("Copiar da outra edição do DarkHub", "Copy from the other DarkHub edition"), !busy).clicked() {
                    let (t, from) = (I18n::new(t.lang), self.electron.join("winapp2.ini"));
                    self.go(ui.ctx(), Doing::Defs, move |d| install_defs(&from, d, &t).map_or_else(fail, |()| json!({ "ok": true, "say": t.t("cleaner.defs.updated") })));
                }
                if self.local.defs.is_some() && ui::button(ui, t.t("cleaner.defs.remove"), !busy).clicked() {
                    self.go(ui.ctx(), Doing::Defs, |d| {
                        let _ = std::fs::remove_file(d.join("winapp2.ini.bak"));
                        std::fs::remove_file(d.join("winapp2.ini")).map_or_else(fail, |()| json!({ "ok": true }))
                    });
                }
            });
        });
    }
}

fn defs_args(dir: &Path) -> Vec<String> {
    let f = dir.join("winapp2.ini");
    if f.exists() { vec!["--winapp2".into(), f.to_string_lossy().into_owned()] } else { vec![] }
}
/// By its full path: a program with the same name elsewhere must not run.
fn sys_exe(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into())).join("System32").join(name)
}

impl dh_core::Page for Page {
    fn open_tab(&mut self, t: &str) {
        self.tab = match t {
            "browsers" => Tab::Browsers,
            "registry" => Tab::Registry,
            "defs" => Tab::Defs,
            _ => Tab::Files,
        };
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        ui::title(ui, t.t("cleaner.title"), t.tx("Arquivos temporários, caches, bancos dos navegadores e entradas mortas do registro. Tudo começa em simulação.", "Temporary files, caches, browser databases and dead registry entries. Everything starts as a simulation."));
        self.receive(ui.ctx(), t);
        if self.targets.is_none() && !self.job.running() && self.error.is_none() {
            self.load(ui.ctx());
        }
        ui::tabs(ui, &mut self.tab, &[(Tab::Files, t.t("cleaner.tab.files")), (Tab::Browsers, t.t("cleaner.tab.browsers")), (Tab::Registry, t.t("cleaner.tab.registry")), (Tab::Defs, t.t("cleaner.tab.defs"))]);
        if let Some(e) = &self.error {
            ui::notice(ui, P.bad, e);
        }
        if let Some(s) = &self.said {
            ui::notice(ui, P.ok, s);
        }
        if self.job.running() {
            ui.horizontal(|ui| {
                dh_core::ui::spinner(ui);
                if self.doing == Doing::Targets {
                    ui.label(t.t("cleaner.loading"));
                }
            });
        }
        match self.tab {
            Tab::Files => self.files(ui, t),
            Tab::Browsers => self.browser_tab(ui, t),
            Tab::Registry => self.registry(ui, t),
            Tab::Defs => self.defs(ui, t),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::tests::Dir;
    use dh_core::i18n::Lang;
    use egui_kittest::{Harness, kittest::Queryable};

    fn ini(entries: usize) -> String {
        "; Version: 251201\n".to_string() + &(0..entries).map(|i| format!("[App {i} *]\nLangSecRef=3021\nDetectFile=%AppData%\\App{i}\nFileKey1=%AppData%\\App{i}|*.log\n\n")).collect::<String>()
    }

    #[test]
    fn definitions_are_checked_before_they_are_used() {
        let (d, t) = (Dir::new("defs"), I18n::new(Lang::En));
        assert_eq!(check_defs(ini(120).as_bytes(), &t), Ok(("251201".into(), 120)));
        for bad in [ini(20), ini(120).replace("Version", "V"), ini(120).replacen('\n', "\n<html>", 1), ini(120) + "\0", String::new()] {
            assert!(check_defs(bad.as_bytes(), &t).is_err());
        }
        let (dir, new) = (d.0.join("c"), d.0.join("new"));
        std::fs::write(&new, ini(100)).unwrap();
        install_defs(&new, &dir, &t).unwrap();
        std::fs::write(&new, "junk").unwrap();
        assert!(install_defs(&new, &dir, &t).is_err()); // the good one stays
        assert_eq!(read_local(&dir, &d.0).defs.unwrap().1, 100);
        std::fs::write(&new, ini(130)).unwrap();
        install_defs(&new, &dir, &t).unwrap();
        assert_eq!((std::fs::read_to_string(dir.join("winapp2.ini.bak")).unwrap(), read_local(&dir, &d.0).defs.unwrap().1), (ini(100), 130));
        assert_eq!(defs_args(&dir).len(), 2);
    }
    #[test]
    fn one_app_paths_key_is_not_two() {
        let k = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\";
        assert!(mirrored(&format!("{k}App Paths\\x.exe")) && !mirrored(&format!("{k}Run")));
        assert!(!mirrored(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\x.exe"));
    }
    #[test]
    fn only_our_own_backups_can_be_restored() {
        let utf16 = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        assert!(whole_pc(&utf16("x\r\n[HKEY_LOCAL_MACHINE\\SOFTWARE]")) && !whole_pc(&utf16("[HKEY_CURRENT_USER\\Software]")) && !whole_pc(&[]));
        assert!(backup_name("registro-2026-01-02T03-04-05-678.reg"));
        for s in ["..\\x.reg", "C:\\x.reg", "x.txt", ".reg", "a b.reg", "a.b.reg"] {
            assert!(!backup_name(s), "{s}");
        }
    }

    /// The downloaded list is never ticked for the user, nor is what has a warning; cookies are named.
    #[test]
    fn only_harmless_own_items_start_ticked() {
        let t = I18n::new(Lang::En);
        let mut p = Page::at("x".into(), "y".into(), vec![]);
        p.doing = Doing::Targets;
        let ctx = egui::Context::default();
        p.job.start(&ctx, || (json!({ "ok": true, "targets": [
            { "id": "dh:user-temp", "source": "builtin" }, { "id": "dh:crash-dumps", "source": "builtin", "warning": "x" }, { "id": "w2:A", "source": "winapp2" }, { "id": "w2:C", "source": "winapp2", "personal": true },
        ] }), Local::default()));
        while p.targets.is_none() {
            p.receive(&ctx, &t);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(p.chosen.iter().collect::<Vec<_>>(), ["dh:user-temp"]);
        let all = p.targets.as_ref().unwrap();
        assert!(warning(&t, &all[1], None).unwrap().contains("crashes") && warning(&t, &all[3], None).unwrap().contains("cookies"));
        assert!(warning(&t, &all[2], None).is_none() && warning(&t, &all[2], Some(&json!({ "personal": 2 }))).is_some());
    }

    /// Simulate, clean and see it gone, in a pretend Windows inside a temporary folder.
    #[test]
    fn simulates_then_deletes() {
        let d = Dir::new("clean");
        let temp = d.0.join("pc\\Users\\me\\AppData\\Local\\Temp");
        std::fs::create_dir_all(&temp).unwrap();
        let file = temp.join("old.tmp");
        std::fs::write(&file, vec![1; 5000]).unwrap();
        std::fs::File::options().write(true).open(&file).unwrap().set_times({
            use std::os::windows::fs::FileTimesExt;
            let old = std::time::SystemTime::now() - Duration::from_secs(90 * 86400);
            std::fs::FileTimes::new().set_modified(old).set_created(old)
        }).unwrap();
        let page = Page::at(d.0.join("data"), d.0.join("none"), vec!["--test-root".into(), d.0.join("pc").to_string_lossy().into()]);
        let sensors = dh_core::sensors::Sensors::start(|| {});
        let mut first = true;
        let mut h = Harness::builder().with_size(egui::vec2(1100.0, 1200.0)).build_ui_state(move |ui, p: &mut Page| {
            if std::mem::take(&mut first) {
                egui_extras::install_image_loaders(ui.ctx());
                theme::install(ui.ctx());
            }
            dh_core::Page::show(p, ui, &mut Cx { t: &I18n::new(Lang::En), sensors: &sensors, go: &mut None });
        }, page);
        let wait = |h: &mut Harness<'_, Page>, f: fn(&Page) -> bool, what: &str| {
            for _ in 0..500 {
                h.step();
                if f(h.state()) {
                    return h.run_steps(2);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("waited too long for {what}: {:?}", h.state().error);
        };
        wait(&mut h, |p| p.targets.is_some(), "the list");
        h.get_by_label("Analyze (simulation)").click();
        wait(&mut h, |p| p.plan.is_some(), "the simulation");
        assert!(file.exists() && n(&h.state().plan.as_ref().unwrap()["total"], "bytes") == 5000.0);
        h.get_by_label("Clean...").click();
        h.run_steps(3);
        h.get_by_label("Delete").click();
        wait(&mut h, |p| p.done.is_some(), "the cleanup");
        assert!(!file.exists() && h.state().error.is_none());
        assert_eq!(n(&h.state().done.as_ref().unwrap()["total"], "bytes"), 5000.0);
    }
}
