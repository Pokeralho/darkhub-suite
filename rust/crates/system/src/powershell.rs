//! PowerShell screen: policy, DarkOS scripts, ready-made tools, the hosts file and the user's own scripts.
use crate::pstools::{self, Out, TOOLS, Tool, Values};
use crate::{Msg, Task, hosts, wifi, winget};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, settings, sys};
use eframe::egui::{self, Color32, RichText, Ui};
use egui_extras::{Column, TableBuilder};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Default, Debug)]
enum Tab {
    #[default]
    Overview,
    System,
    Apps,
    Disk,
    Network,
    Maintenance,
    Custom,
}
impl Tab {
    fn category(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Apps => "apps",
            Self::Disk => "disk",
            Self::Network => "network",
            Self::Maintenance => "maintenance",
            _ => "",
        }
    }
}

/// A table that only draws the visible rows. `cell` gives the text and its colour.
pub fn grid(ui: &mut Ui, id: &str, head: &[&str], widths: &[f32], rows: usize, height: f32, cell: impl Fn(usize, usize) -> (String, Color32)) {
    egui::ScrollArea::horizontal().id_salt(id).show(ui, |ui| {
        let mut b = TableBuilder::new(ui).id_salt(id).striped(true).resizable(true).max_scroll_height(height).auto_shrink([false, true]);
        for w in widths {
            b = b.column(Column::initial(*w).at_least(40.0).clip(true));
        }
        b.header(24.0, |mut h| {
            for c in head {
                h.col(|ui| { ui.label(RichText::new(*c).size(12.0).color(P.muted)); });
            }
        }).body(|b| b.rows(24.0, rows, |mut r| {
            let i = r.index();
            for c in 0..head.len() {
                r.col(|ui| {
                    let (s, color) = cell(i, c);
                    let l = ui.add(egui::Label::new(RichText::new(&s).size(12.5).color(color)).truncate());
                    l.context_menu(|ui| if ui.button("Copiar / Copy").clicked() {
                        ui.ctx().copy_text(s.clone());
                        ui.close();
                    });
                });
            }
        }));
    });
}

struct Script {
    path: PathBuf,
    signature: String,
}

struct Overview {
    policies: Result<Vec<(String, String)>, String>,
    scripts: Result<Vec<Script>, String>,
    pwsh: Option<PathBuf>,
}

fn script_root() -> PathBuf {
    PathBuf::from(std::env::var_os("ProgramData").unwrap_or_default()).join("DarkOS")
}

/// .ps1 files really inside the DarkOS folder: a link that leads out of it does not count.
fn scripts(root: &Path) -> Vec<PathBuf> {
    fn walk(root: &Path, d: &Path, depth: u32, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            let Ok(k) = e.file_type() else { continue };
            if k.is_dir() && depth < 4 {
                walk(root, &p, depth + 1, out);
            } else if k.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ps1")) && std::fs::canonicalize(&p).is_ok_and(|c| c.starts_with(root)) && out.len() < 200 {
                out.push(p);
            }
        }
    }
    let mut out = vec![];
    if let Ok(r) = std::fs::canonicalize(root) {
        walk(&r, root, 0, &mut out);
    }
    out.sort();
    out
}

fn overview() -> Overview {
    // "Process" is only the PowerShell that answered this, which DarkHub starts with its own policy
    let policies = crate::ps_json(&["policies"], &Value::Null, 60).map(|v| crate::list(&v).iter().filter(|p| crate::text(p, "scope") != "Process").map(|p| (crate::text(p, "scope").to_string(), crate::text(p, "policy").to_string())).collect());
    let files: Vec<String> = scripts(&script_root()).iter().map(|p| p.display().to_string()).collect();
    let scripts = if files.is_empty() { Ok(vec![]) } else { crate::signatures(&files).map(|s| files.iter().map(|f| Script { path: f.into(), signature: s.get(f).map_or("Unknown".into(), |x| x.0.clone()) }).collect()) };
    let pwsh = std::env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join(r"PowerShell\7\pwsh.exe")).filter(|p| p.is_file());
    Overview { policies, scripts, pwsh }
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct Snippet {
    #[serde(default)]
    name: String,
    #[serde(default, alias = "script", alias = "content", alias = "body")]
    code: String,
}

fn snippets() -> Vec<Snippet> {
    if settings::data_dir().join("ps-snippets.json").is_file() {
        return settings::load("ps-snippets");
    }
    std::fs::read(settings::electron_dir().join("pstools-snippets.json")).map(|b| import(&b)).unwrap_or_default()
}

fn import(b: &[u8]) -> Vec<Snippet> {
    let v: Value = serde_json::from_slice(b).unwrap_or_default();
    let l = if v.is_array() { &v } else { &v["snippets"] };
    crate::list(l).into_iter().filter_map(|s| serde_json::from_value(s).ok()).filter(|s: &Snippet| !s.name.is_empty() && !s.code.is_empty()).take(200).collect()
}

enum Ask {
    Tool,
    Script(PathBuf, String),
    Custom,
    Hosts(String),
    Upgrade(Option<String>),
    /// Name and text that take the place of a script not saved yet.
    Load(String, String),
    /// Unsaved edits of the hosts file go: to a copy, or back to the file.
    HostsText(Option<String>),
}

enum Finished {
    Tool(Result<Out, String>),
    Code(Result<i32, String>),
    Upgrade(Result<String, String>),
}

#[derive(Default)]
struct HostsEditor {
    text: String,
    saved: String,
    backups: Vec<PathBuf>,
    edit: bool,
}

#[derive(Default)]
pub struct Page {
    tab: Tab,
    over: Option<Overview>,
    over_job: Job<Overview>,
    tool: HashMap<&'static str, &'static str>,
    values: HashMap<&'static str, Values>,
    task: Task<Finished>,
    /// Tool the result below belongs to.
    shown: &'static str,
    rows: Vec<Map<String, Value>>,
    visible: Vec<usize>,
    filter: String,
    file: Option<PathBuf>,
    ask: Option<Ask>,
    keys: HashMap<String, Result<String, String>>,
    key_job: Job<(String, Result<String, String>)>,
    hosts: Option<Result<HostsEditor, String>>,
    code: String,
    /// `code` as it was loaded: until it differs there is nothing to lose.
    loaded: String,
    snippets: Option<Vec<Snippet>>,
    name: String,
    use_pwsh: bool,
    folder: String,
    profile: bool,
    msg: Msg,
}

fn word(t: &I18n, key: String, fallback: &str) -> String {
    let s = t.t(&key);
    if s == key { fallback.into() } else { s.into() }
}

fn tool_name(t: &I18n, x: &Tool) -> String {
    word(t, format!("psx.tool.{}.name", x.id), &x.name)
}

impl Page {
    #[cfg(test)]
    pub fn type_code(&mut self, s: &str) {
        self.code = s.into();
    }

    /// Puts a script in the editor; asks first when the text there is not kept anywhere.
    fn load(&mut self, name: String, code: String) {
        if self.code.trim().is_empty() || self.code == self.loaded || self.snippets.get_or_insert_with(snippets).iter().any(|s| s.code == self.code) {
            self.put(name, code);
        } else {
            self.ask = Some(Ask::Load(name, code));
        }
    }
    fn put(&mut self, name: String, code: String) {
        (self.name, self.loaded, self.code, self.tab) = (name, code.clone(), code, Tab::Custom);
    }
    fn hosts_text(&mut self, to: Option<String>, t: &I18n) {
        match (to, &mut self.hosts) {
            (Some(s), Some(Ok(h))) => {
                (h.text, h.edit) = (s, true);
                self.msg = Some((true, t.t("psx.hosts.backupLoaded").into()));
            }
            _ => self.hosts = None,
        }
    }

    fn overview(&mut self, ui: &mut Ui, t: &I18n) {
        if self.over.is_none() && !self.over_job.running() {
            self.over_job.start(ui.ctx(), overview);
        }
        if let Some(Ok(o)) = self.over_job.poll() {
            self.over = Some(o);
        }
        let Some(o) = &self.over else {
            dh_core::ui::spinner(ui);
            return;
        };
        ui::section(ui, t.t("pstools.policy.title"));
        match &o.policies {
            Err(e) => ui::notice(ui, P.bad, &format!("{} {}", t.t("pstools.error"), crate::explain(t, e))),
            Ok(l) => {
                ui.label(RichText::new(format!("{}: {}", t.t("pstools.policy.effective"), pstools::effective(l))).font(theme::medium(14.0)).color(P.strong));
                ui::facts(ui, "policies", l);
            }
        }
        dh_core::ui::fold(t.tx("O que isso significa", "What this means")).show(ui, |ui| {
            for k in ["explain", "explainRestricted", "explainRemoteSigned", "explainAllSigned", "explainUnrestricted"] {
                ui::help(ui, t.t(&format!("pstools.policy.{k}")));
            }
        });
        ui.add_space(10.0);

        ui::section(ui, t.tx("Abrir um terminal", "Open a terminal"));
        ui.horizontal(|ui| {
            let l = ui.label(t.t("psx.term.folder"));
            ui.add(egui::TextEdit::singleline(&mut self.folder).hint_text(r"C:\").desired_width(320.0)).labelled_by(l.id);
            if ui::button(ui, t.t("psx.form.choose"), true).clicked() {
                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                    self.folder = d.display().to_string();
                }
            }
        });
        let mut open = false;
        ui.horizontal(|ui| {
            if o.pwsh.is_some() {
                dh_core::ui::choice(ui, &mut self.use_pwsh, false, "Windows PowerShell 5.1");
                dh_core::ui::choice(ui, &mut self.use_pwsh, true, "PowerShell 7");
            }
            dh_core::ui::check(ui, &mut self.profile, t.t("psx.term.profile"));
            open = ui::button(ui, t.tx("Abrir terminal", "Open terminal"), true).clicked();
        });
        ui::help(ui, if sys::elevated() { t.tx("O DarkHub está como administrador, então o terminal também abre como administrador.", "DarkHub is running as administrator, so the terminal also opens as administrator.") } else { t.tx("Abre sem permissão de administrador. Para um terminal de administrador, reabra o DarkHub como administrador.", "Opens without administrator rights. For an administrator terminal, reopen DarkHub as administrator.") });
        if open {
            let exe = o.pwsh.clone().filter(|_| self.use_pwsh).unwrap_or_else(|| PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default()).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
            self.msg = terminal(&exe, self.folder.trim(), self.profile).err().map(|e| (false, crate::explain(t, &e)));
        }
        ui.add_space(10.0);

        ui::section(ui, t.t("pstools.scripts.title"));
        if !script_root().is_dir() {
            ui::help(ui, t.t("pstools.scripts.noRoot"));
            return;
        }
        ui::help(ui, t.t("pstools.scripts.hint"));
        let mut read = None;
        match &o.scripts {
            Err(e) => ui::notice(ui, P.bad, &format!("{} {}", t.t("pstools.scripts.error"), crate::explain(t, e))),
            Ok(l) if l.is_empty() => { ui::help(ui, t.t("pstools.scripts.none")); }
            Ok(l) => {
                for s in l {
                    let name = s.path.file_name().unwrap_or_default().to_string_lossy();
                    crate::row(ui, &name, &s.path.display().to_string(), |ui| {
                        ui.push_id(&s.path, |ui| {
                            if ui::button(ui, t.t("pstools.scripts.run"), !self.task.running()).clicked() {
                                self.ask = Some(Ask::Script(s.path.clone(), s.signature.clone()));
                            }
                            if ui::button(ui, t.tx("Ler", "Read"), true).clicked() {
                                match std::fs::read_to_string(&s.path) {
                                    Ok(c) => read = Some(c),
                                    Err(e) => self.msg = Some((false, e.to_string())),
                                }
                            }
                            let ok = s.signature == "Valid";
                            ui.label(RichText::new(word(t, format!("pstools.sig.{}", s.signature), &s.signature)).size(12.0).color(if ok { P.ok } else { P.muted }));
                        });
                    });
                }
            }
        }
        if let Some(c) = read {
            self.load(String::new(), c);
        }
        if self.shown == "script" {
            self.output(ui, t);
        }
    }

    fn output(&mut self, ui: &mut Ui, t: &I18n) {
        if self.task.live.is_none() {
            return;
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui::section(ui, t.t("psx.custom.output"));
            if self.task.running() {
                dh_core::ui::spinner(ui);
                if ui::button(ui, t.t("psx.custom.stop"), true).clicked() {
                    self.task.stop();
                }
            } else if ui::button(ui, t.t("psx.result.copy"), true).clicked() {
                if let Some(l) = &self.task.live {
                    let s = l.text.lock().map(|t| t.1.iter().cloned().collect::<Vec<_>>().join("\r\n")).unwrap_or_default();
                    ui.ctx().copy_text(s);
                }
            }
        });
        ui::card(ui, |ui| self.task.log(ui, "ps-out", 320.0));
    }

    fn form(&mut self, ui: &mut Ui, t: &I18n, x: &'static Tool) {
        let bad = pstools::check(x, self.values.entry(&x.id).or_insert_with(|| x.defaults()));
        let v = self.values.get_mut(x.id.as_str()).expect("just added");
        if x.params.is_empty() {
            ui::help(ui, t.t("psx.form.noParams"));
        }
        egui::Grid::new(("form", &x.id)).num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            for p in &x.params {
                let name = word(t, format!("psx.param.{}.{}", x.id, p.key), &p.label);
                let cur = v.entry(p.key.clone()).or_insert_with(|| p.default.clone());
                if p.kind == "bool" {
                    ui.label("");
                    let mut on = cur.as_bool().unwrap_or(false);
                    if dh_core::ui::check(ui, &mut on, name).changed() {
                        *cur = on.into();
                    }
                    ui.end_row();
                    continue;
                }
                let label = name;
                let l = ui.add(egui::Label::new(RichText::new(&label).color(P.soft)).extend());
                ui.horizontal(|ui| match p.kind.as_str() {
                    "number" => {
                        let mut n = cur.as_i64().unwrap_or(0);
                        if ui.add(egui::DragValue::new(&mut n).range(p.min.unwrap_or(0)..=p.max.unwrap_or(i64::MAX))).labelled_by(l.id).changed() {
                            *cur = n.into();
                        }
                    }
                    "select" => {
                        let name = |o: &pstools::Choice| word(t, format!("psx.opt.{}.{}.{}", x.id, p.key, o.value), &o.label);
                        let mut s = cur.as_str().unwrap_or("").to_string();
                        let text = p.options.iter().find(|o| o.value == s).map(name).unwrap_or_default();
                        let combo = dh_core::ui::combo((&x.id, &p.key)).width(260.0).selected_text(text).show_ui(ui, |ui| for o in &p.options {
                            dh_core::ui::choice(ui, &mut s, o.value.clone(), name(o));
                        });
crate::named(&combo.response, &label);
                        *cur = s.into();
                    }
                    kind => {
                        let mut s = cur.as_str().unwrap_or("").to_string();
                        ui.add(egui::TextEdit::singleline(&mut s).desired_width(320.0)).labelled_by(l.id);
                        if (kind == "folder" || kind == "savePath") && ui::button(ui, t.t("psx.form.choose"), true).clicked() {
                            let d = rfd::FileDialog::new();
                            let got = if kind == "folder" { d.pick_folder() } else { d.add_filter("HTML", &["html"]).set_file_name(format!("{}.html", x.id)).save_file() };
                            if let Some(f) = got {
                                s = f.display().to_string();
                            }
                        }
                        *cur = s.into();
                    }
                });
                ui.end_row();
                if let Some((_, e)) = bad.iter().find(|b| b.0 == p.key) {
                    ui.label("");
                    let s = t.t(&format!("psx.err.{e}")).replace("{min}", &p.min.unwrap_or(0).to_string()).replace("{max}", &p.max.map_or(String::new(), |m| m.to_string()));
                    ui.label(RichText::new(s).size(12.0).color(if *e == "required" { P.muted } else { P.bad }));
                    ui.end_row();
                }
            }
        });
        let (changes, admin) = (x.changes(v), x.needs_admin(v));
        if admin {
            ui::admin_gate(ui, t, "powershell");
        }
        ui.horizontal(|ui| {
            let ready = bad.is_empty() && !self.task.running() && (!admin || sys::elevated());
            if ui::primary(ui, t.t(if changes { "psx.runChanges" } else { "psx.run" }), ready).clicked() {
                if changes { self.ask = Some(Ask::Tool) } else { self.run(ui.ctx(), x) }
            }
            if ui::button(ui, t.t("psx.reset"), !x.params.is_empty()).clicked() {
                self.values.insert(&x.id, x.defaults());
            }
            ui.label(RichText::new(t.t(if changes { "psx.badge.changes" } else { "psx.badge.readOnly" })).size(12.0).color(if changes { P.warn } else { P.muted }));
        });
    }

    fn run(&mut self, ctx: &egui::Context, x: &'static Tool) {
        (self.shown, self.msg, self.file) = (&x.id, None, None);
        self.rows.clear();
        self.visible.clear();
        self.filter.clear();
        self.keys.clear();
        let v = self.values.get(x.id.as_str()).cloned().unwrap_or_else(|| x.defaults());
        self.task.start(ctx, move |l| Finished::Tool(pstools::run(x, &v, l)));
    }

    fn tools(&mut self, ui: &mut Ui, t: &I18n) {
        let cat = self.tab.category();
        let list: Vec<&'static Tool> = TOOLS.iter().filter(|x| x.category == cat).collect();
        let cur = *self.tool.entry(cat).or_insert(&list[0].id);
        ui.horizontal_wrapped(|ui| {
            for x in &list {
                if dh_core::ui::pick(ui, cur == x.id, tool_name(t, x)).clicked() {
                    self.tool.insert(cat, &x.id);
                }
            }
        });
        ui.add_space(6.0);
        let x = list.iter().find(|x| x.id == cur).copied().unwrap_or(list[0]);
        ui::card(ui, |ui| {
            ui.label(RichText::new(tool_name(t, x)).font(theme::medium(14.0)).color(P.strong));
            ui::help(ui, &word(t, format!("psx.tool.{}.desc", x.id), &x.desc));
            if x.id != "hosts" {
                self.form(ui, t, x);
            }
        });
        if x.id == "hosts" {
            return self.hosts(ui, t);
        }
        if self.shown != x.id {
            return;
        }
        if matches!(x.id.as_str(), "sfc" | "dism" | "batteryReport" | "energyReport") || (x.id == "wingetUpgrades" && self.rows.is_empty() && self.task.live.is_some() && !self.task.last().is_empty()) {
            self.output(ui, t);
        } else if self.task.running() {
            ui.horizontal(|ui| {
                dh_core::ui::spinner(ui);
                ui.label(t.t("psx.running"));
                if ui::button(ui, t.t("psx.custom.stop"), true).clicked() {
                    self.task.stop();
                }
            });
        }
        if let Some(f) = self.file.clone() {
            ui.horizontal(|ui| {
                if ui::button(ui, t.t("psx.result.open"), true).clicked() {
                    sys::open_path(&f);
                }
                if ui::button(ui, t.t("psx.result.reveal"), true).clicked() {
                    sys::show_in_folder(&f);
                }
            });
        }
        self.table(ui, t, x);
    }

    fn table(&mut self, ui: &mut Ui, t: &I18n, x: &'static Tool) {
        if self.rows.is_empty() {
            return;
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text(t.t("psx.result.filter")).desired_width(240.0)).changed() {
                let q = self.filter.trim().to_lowercase();
                self.visible = (0..self.rows.len()).filter(|i| q.is_empty() || self.rows[*i].values().any(|v| pstools::cell(v).to_lowercase().contains(&q))).collect();
            }
            ui.label(RichText::new(format!("{} {}", self.visible.len(), t.t("psx.result.rows"))).color(P.muted));
            if ui::button(ui, t.t("psx.result.copy"), true).clicked() {
                ui.ctx().copy_text(pstools::plain(&self.picked()));
            }
            if ui::button(ui, t.t("psx.result.export"), true).clicked() {
                if let Some(f) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).add_filter("JSON", &["json"]).add_filter("TXT", &["txt"]).set_file_name(format!("{}.csv", x.id)).save_file() {
                    let r = self.picked();
                    let text = match f.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase().as_str() {
                        "json" => serde_json::to_string_pretty(&r).unwrap_or_default(),
                        "txt" => pstools::plain(&r),
                        _ => pstools::csv(&r),
                    };
                    self.msg = Some(match std::fs::write(&f, text) {
                        Ok(()) => (true, format!("{} {}", t.t("psx.result.exported"), f.display())),
                        Err(e) => (false, format!("{} {e}", t.t("psx.result.exportFail"))),
                    });
                }
            }
            if x.id == "wingetUpgrades" && ui::button(ui, t.t("psx.winget.upgradeAll"), !self.task.running()).clicked() {
                self.ask = Some(Ask::Upgrade(None));
            }
        });
        if x.id == "wifiProfiles" || x.id == "wingetUpgrades" {
            return self.actions(ui, t, x);
        }
        let mut cols: Vec<&String> = vec![];
        for k in self.rows.iter().take(50).flat_map(|r| r.keys()) {
            if !cols.contains(&k) {
                cols.push(k);
            }
        }
        let head: Vec<String> = cols.iter().map(|c| word(t, format!("psx.col.{c}"), c)).collect();
        let head: Vec<&str> = head.iter().map(String::as_str).collect();
        // wide enough for what is in the first rows
        let widths: Vec<f32> = cols.iter().map(|c| self.visible.iter().take(60).map(|i| self.rows[*i].get(*c).map_or(0, |v| pstools::cell(v).chars().count())).max().unwrap_or(0).max(c.len() + 2) as f32 * 7.2 + 12.0).map(|w| w.clamp(60.0, 420.0)).collect();
        grid(ui, &x.id, &head, &widths, self.visible.len(), 460.0, |i, c| {
            let v = self.rows[self.visible[i]].get(cols[c]).cloned().unwrap_or_default();
            let bad = cols[c] == "Result" && v == "Failed" || cols[c] == "Health" && v != "Healthy";
            (pstools::cell(&v), if bad { P.bad } else { P.text })
        });
    }

    fn picked(&self) -> Vec<Map<String, Value>> {
        self.visible.iter().map(|i| self.rows[*i].clone()).collect()
    }

    /// Lists with something to do in each line.
    fn actions(&mut self, ui: &mut Ui, t: &I18n, x: &'static Tool) {
        if let Some(Ok((n, r))) = self.key_job.poll() {
            self.keys.insert(n, r);
        }
        for i in self.visible.clone() {
            let r = &self.rows[i];
            let s = |k: &str| r.get(k).map(pstools::cell).unwrap_or_default();
            let name = s("Name");
            if x.id == "wingetUpgrades" {
                let id = s("Id");
                crate::row(ui, &name, &format!("{id}   {} > {}", s("Version"), s("Available")), |ui| {
                    ui.push_id(i, |ui| if ui::button(ui, t.t("psx.winget.upgrade"), !self.task.running()).clicked() {
                        self.ask = Some(Ask::Upgrade(Some(id.clone())));
                    });
                });
                continue;
            }
            let d = [s("Authentication"), s("Encryption"), s("ConnectionMode")].join(" · ");
            crate::row(ui, &name, &d, |ui| {
                ui.push_id(i, |ui| match self.keys.get(&name).cloned() {
                    Some(r) => {
                        if ui::button(ui, t.t("psx.wifi.hide"), true).clicked() {
                            self.keys.remove(&name);
                        }
                        match r {
                            Ok(k) => { ui.label(RichText::new(if k.is_empty() { "--".into() } else { k }).font(theme::mono(13.0)).color(P.strong)); }
                            Err(e) => { ui.label(RichText::new(if e == "protected" { t.tx("Só como administrador", "Administrator only").into() } else { format!("{} {e}", t.t("psx.wifi.fail")) }).color(P.warn)); }
                        }
                    }
                    None => if ui::button(ui, t.t("psx.wifi.reveal"), !self.key_job.running()).clicked() {
                        let n = name.clone();
                        self.key_job.start(ui.ctx(), move || {
                            let r = wifi::key(&n);
                            (n, r)
                        });
                    },
                });
            });
        }
    }

    fn hosts(&mut self, ui: &mut Ui, t: &I18n) {
        let h = self.hosts.get_or_insert_with(|| hosts::read().map(|h| HostsEditor { saved: h.text.clone(), text: h.text, backups: hosts::backups(), edit: false }));
        let h = match h {
            Ok(h) => h,
            Err(e) => {
                let e = e.clone();
                ui::notice(ui, P.bad, &e);
                if ui::button(ui, t.t("psx.hosts.reload"), true).clicked() {
                    self.hosts = None;
                }
                return;
            }
        };
        ui::admin_gate(ui, t, "powershell");
        let mut to = None;
        ui.horizontal(|ui| {
            dh_core::ui::check(ui, &mut h.edit, t.t("psx.hosts.edit"));
            if h.edit && ui::primary(ui, t.t("psx.hosts.save"), h.text != h.saved && sys::elevated() && !self.task.running()).clicked() {
                self.ask = Some(Ask::Hosts(h.text.clone()));
            }
            if ui::button(ui, t.t("psx.hosts.reload"), true).clicked() {
                to = Some(None);
            }
            if !h.backups.is_empty() {
                let combo = dh_core::ui::combo("hosts-bak").selected_text(t.t("psx.hosts.backups")).show_ui(ui, |ui| for b in &h.backups {
                    if dh_core::ui::pick(ui, false, b.file_stem().unwrap_or_default().to_string_lossy()).clicked() {
                        match hosts::read_backup(b) {
                            Ok(s) => to = Some(Some(s)),
                            Err(e) => self.msg = Some((false, e)),
                        }
                    }
                });
crate::named(&combo.response, t.t("psx.hosts.backups"));
            }
        });
        if h.edit {
            egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| ui.add(egui::TextEdit::multiline(&mut h.text).code_editor().desired_width(f32::INFINITY).desired_rows(18)));
        } else {
            let l: Vec<(String, String)> = hosts::entries(&h.text).map(|(ip, n)| (ip.to_string(), n.join(" "))).collect();
            if l.is_empty() {
                ui::help(ui, t.t("psx.hosts.empty"));
            } else {
                grid(ui, "hosts", &["IP", t.t("psx.hosts.names")], &[160.0, 600.0], l.len(), 420.0, |i, c| (if c == 0 { l[i].0.clone() } else { l[i].1.clone() }, P.text));
            }
        }
        let edited = h.text != h.saved;
        if let Some(to) = to {
            if edited { self.ask = Some(Ask::HostsText(to)) } else { self.hosts_text(to, t) }
        }
    }

    fn custom(&mut self, ui: &mut Ui, t: &I18n) {
        ui::help(ui, if sys::elevated() { t.tx("O script roda como administrador, com acesso total ao Windows. Execute só o que você confia.", "The script runs as administrator, with full access to Windows. Run only what you trust.") } else { t.t("psx.custom.warning") });
        let list = self.snippets.get_or_insert_with(snippets).clone();
        let mut save = None;
        ui.horizontal(|ui| {
            let combo = dh_core::ui::combo("snip").width(220.0).selected_text(t.t("psx.snip.title")).show_ui(ui, |ui| {
                if list.is_empty() {
                    ui.label(t.t("psx.snip.none"));
                }
                for s in &list {
                    if dh_core::ui::pick(ui, s.name == self.name, &s.name).clicked() {
                        self.load(s.name.clone(), s.code.clone());
                    }
                }
            });
crate::named(&combo.response, t.t("psx.snip.title"));
            ui.add(egui::TextEdit::singleline(&mut self.name).hint_text(t.t("psx.snip.name")).desired_width(200.0));
            let name = self.name.trim().to_string();
            let old = list.iter().position(|s| s.name == name);
            if ui::button(ui, t.t(if old.is_some() { "psx.snip.update" } else { "psx.snip.save" }), !name.is_empty() && !self.code.trim().is_empty() && (old.is_some() || list.len() < 200)).clicked() {
                let mut l = list.clone();
                l.retain(|s| s.name != name);
                l.push(Snippet { name: name.clone(), code: self.code.clone() });
                l.sort_by_key(|s| s.name.to_lowercase());
                save = Some(l);
            }
            if old.is_some() && ui::button(ui, t.t("psx.snip.delete"), true).clicked() {
                let mut l = list.clone();
                l.retain(|s| s.name != name);
                save = Some(l); // the text stays in the editor, so this can be undone by saving again
            }
        });
        if let Some(l) = save {
            self.msg = Some(match settings::save("ps-snippets", &l) {
                Ok(()) => (true, t.tx("Lista de scripts salva.", "Script list saved.").into()),
                Err(e) => (false, e.to_string()),
            });
            self.snippets = Some(l);
        }
        egui::ScrollArea::vertical().id_salt("ps-code").max_height(320.0).show(ui, |ui| ui.add(egui::TextEdit::multiline(&mut self.code).code_editor().desired_width(f32::INFINITY).desired_rows(12).hint_text("Get-Process | Sort-Object CPU -Descending | Select-Object -First 10")));
        let long = self.code.chars().count() > 200_000;
        if long {
            ui::notice(ui, P.warn, t.t("psx.err.length"));
        }
        ui.horizontal(|ui| {
            if ui::primary(ui, t.t("psx.run"), !self.code.trim().is_empty() && !long && !self.task.running()).clicked() {
                self.ask = Some(Ask::Custom);
            }
            if ui::button(ui, t.t("psx.custom.clear"), !self.code.is_empty()).clicked() {
                self.load(String::new(), String::new());
            }
        });
        if self.shown == "custom" {
            self.output(ui, t);
        }
    }

    fn questions(&mut self, ctx: &egui::Context, t: &I18n) {
        let Some(a) = self.ask.take() else { return };
        let (q, text, go) = match &a {
            Ask::Tool => {
                let x = self.current();
                let v = self.values.get(x.id.as_str()).cloned().unwrap_or_default();
                let l: Vec<String> = x.params.iter().filter_map(|p| Some(format!("{}: {}", word(t, format!("psx.param.{}.{}", x.id, p.key), &p.label), pstools::cell(v.get(&p.key)?)))).collect();
                (t.t("psx.confirm.changesTitle"), format!("{}\n\n{}", tool_name(t, x), l.join("\n")), t.t("psx.confirm.run"))
            }
            Ask::Script(p, sig) => (t.t("pstools.confirm.title"), format!("{}\n\n{}", p.display(), t.t(if sig == "Valid" { "pstools.confirm.signed" } else { "pstools.confirm.unsigned" })), t.t("pstools.scripts.run")),
            Ask::Custom => {
                let n = self.code.lines().count();
                let first: String = self.code.lines().take(12).collect::<Vec<_>>().join("\n").chars().take(700).collect();
                (t.t(if sys::elevated() { "psx.custom.confirmElevated" } else { "psx.custom.confirm" }), format!("{n} {}\n\n{first}", t.t("psx.custom.lines")), t.t("psx.confirm.run"))
            }
            Ask::Hosts(new) => {
                let (add, del) = hosts::diff(self.hosts.as_ref().and_then(|h| h.as_ref().ok()).map_or("", |h| &h.saved), new);
                let show = |sign: &str, l: &[String]| l.iter().take(10).map(|x| format!("{sign} {x}")).collect::<Vec<_>>().join("\n") + if l.len() > 10 { "\n..." } else { "" };
                (t.t("psx.hosts.confirmTitle"), format!("{}\n+{}  -{}\n\n{}\n{}", t.t("psx.hosts.confirmBody"), add.len(), del.len(), show("+", &add), show("-", &del)), t.t("psx.hosts.confirmSave"))
            }
            Ask::Load(..) => (t.tx("Descartar o script do editor?", "Discard the script in the editor?"), t.tx("O texto que está no editor não foi salvo na sua lista e vai se perder.", "The text in the editor was not saved to your list and will be lost.").into(), t.tx("Descartar", "Discard")),
            Ask::HostsText(_) => (t.tx("Descartar a edição do arquivo hosts?", "Discard the edit of the hosts file?"), t.tx("O que você mudou aqui ainda não foi salvo e vai se perder.", "What you changed here was not saved yet and will be lost.").into(), t.tx("Descartar", "Discard")),
            Ask::Upgrade(id) => (t.t("psx.winget.upgrade"), format!("{}\n\n{}", id.as_deref().unwrap_or(t.t("psx.winget.upgradeAll")), t.tx("O winget baixa e instala em silêncio, aceitando os termos do programa. Se ele estiver aberto, pode ser fechado.", "winget downloads and installs silently, accepting the program's terms. If it is open, it may be closed.")), t.t("psx.winget.upgrade")),
        };
        match ui::confirm(ctx, t, "ps-ask", q, &text, go) {
            None => self.ask = Some(a),
            Some(false) => {}
            Some(true) => {
                self.msg = None;
                match a {
                    Ask::Tool => {
                        let x = self.current();
                        self.run(ctx, x);
                    }
                    Ask::Script(p, _) => {
                        self.shown = "script";
                        self.task.start(ctx, move |l| Finished::Code(run_file(&p, l)));
                    }
                    Ask::Custom => {
                        self.shown = "custom";
                        let code = self.code.clone();
                        let pwsh = self.over.as_ref().and_then(|o| o.pwsh.clone()).filter(|_| self.use_pwsh);
                        self.task.start(ctx, move |l| Finished::Code(pstools::custom(&code, pwsh.as_deref(), l)));
                    }
                    Ask::Hosts(new) => {
                        let ok = t.t("psx.hosts.saved").to_string();
                        let old = self.hosts.as_ref().and_then(|h| h.as_ref().ok()).map(|h| h.saved.clone()).unwrap_or_default();
                        self.shown = "hosts";
                        self.task.start(ctx, move |_| {
                            let _busy = dh_core::proc::Busy::new("a gravação do arquivo hosts", "the saving of the hosts file");
                            Finished::Upgrade(hosts::change(|now| if now.text == old { check_hosts(&new).map(|()| new) } else { Err("changed".into()) }).map(|()| ok))
                        });
                    }
                    Ask::Load(name, code) => self.put(name, code),
                    Ask::HostsText(to) => self.hosts_text(to, t),
                    Ask::Upgrade(id) => {
                        self.shown = "wingetUpgrades";
                        let (some, left) = (t.t("maint.sum.wingetInstalled").to_string(), t.tx("continua desatualizado", "is still out of date").to_string());
                        self.task.start(ctx, move |l| Finished::Upgrade(upgrade(id, l, &some, &left)));
                    }
                }
            }
        }
    }

    fn current(&self) -> &'static Tool {
        let cat = self.tab.category();
        let id = self.tool.get(cat).copied().unwrap_or("");
        TOOLS.iter().find(|x| x.id == id).unwrap_or(&TOOLS[0])
    }
}

fn check_hosts(s: &str) -> Result<(), String> {
    if s.len() > 1 << 20 || s.contains('\0') { Err("> 1 MB".into()) } else { Ok(()) }
}

fn upgrade(id: Option<String>, l: &crate::Live, some: &str, left: &str) -> Result<String, String> {
    let (ok, wait) = match id {
        Some(id) => {
            let o = winget::update(&id, &l.stop, &mut |s| l.line(s))?;
            if !o { return Err(format!("{id} {left}")) }
            (1, 0)
        }
        None => winget::update_all(&l.stop, &mut |s| l.line(s))?,
    };
    let s = some.replace("{i}", &ok.to_string()).replace("{n}", &(ok + wait).to_string());
    if wait > 0 { Err(s) } else { Ok(s) }
}

fn run_file(p: &Path, l: &crate::Live) -> Result<i32, String> {
    // checked again: the list may be minutes old
    let real = std::fs::canonicalize(p).map_err(|e| e.to_string())?;
    if !std::fs::canonicalize(script_root()).is_ok_and(|r| real.starts_with(r)) {
        return Err("path".into());
    }
    // a script that uses its own folder needs to run as a file
    let code = format!("& {}", dh_core::proc::ps_quote(&p.display().to_string()));
    pstools::custom(&code, None, l)
}

fn terminal(exe: &Path, folder: &str, profile: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let mut c = std::process::Command::new(exe);
    c.args(["-NoLogo", "-NoExit"]);
    if !profile {
        c.arg("-NoProfile");
    }
    if folder.is_empty() {
        c.current_dir(std::env::var_os("USERPROFILE").unwrap_or_else(|| "C:\\".into()));
    } else if Path::new(folder).is_dir() {
        c.current_dir(folder);
    } else {
        return Err("no-folder".into());
    }
    c.creation_flags(0x10).spawn().map(|_| ()).map_err(|e| e.to_string()) // 0x10: its own window
}

impl dh_core::Page for Page {
    fn hidden(&mut self, _: &mut Cx) {
        self.keys.clear(); // a Wi-Fi password does not stay on screen for the next visit
        self.key_job = Job::default();
    }

    fn open_tab(&mut self, s: &str) {
        self.tab = match s {
            "system" => Tab::System,
            "apps" => Tab::Apps,
            "disk" => Tab::Disk,
            "network" => Tab::Network,
            "maintenance" => Tab::Maintenance,
            "custom" => Tab::Custom,
            // a tool by its id
            id => match TOOLS.iter().find(|x| x.id == id) {
                Some(x) => {
                    self.tool.insert(&x.category, &x.id);
                    let c = x.category.clone();
                    return self.open_tab(&c);
                }
                None => Tab::Overview,
            },
        };
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        if let Some(r) = self.task.poll() {
            self.msg = match r {
                Err(()) => Some((false, crate::explain(t, ""))),
                Ok(Finished::Tool(Ok(Out::Table(r)))) => {
                    let none = r.is_empty().then(|| (true, t.t("psx.result.empty").to_string()));
                    self.visible = (0..r.len()).collect();
                    self.rows = r;
                    none
                }
                Ok(Finished::Tool(Ok(Out::Text))) => Some((true, t.tx("Terminou. Leia o resultado abaixo.", "Finished. Read the result below.").into())),
                Ok(Finished::Tool(Ok(Out::File(f)))) => {
                    let s = format!("{} {}", t.t("psx.result.exported"), f.display());
                    self.file = Some(f);
                    Some((true, s))
                }
                Ok(Finished::Code(Ok(c))) => Some((c == 0, format!("{} {c}.", t.t("psx.custom.exit")))),
                Ok(Finished::Upgrade(Ok(s))) => {
                    if self.shown == "hosts" { self.hosts = None } else { self.rows.clear() }
                    Some((true, s))
                }
                Ok(Finished::Upgrade(Err(e))) if e == "changed" => Some((false, t.tx("O arquivo hosts mudou enquanto você editava. Recarregue e faça a edição de novo.", "The hosts file changed while you were editing. Reload it and make the edit again.").into())),
                Ok(Finished::Tool(Err(e)) | Finished::Code(Err(e)) | Finished::Upgrade(Err(e))) => Some((false, pstools::explain(t, &e))),
            };
        }
        ui::title(ui, t.t("pstools.title"), t.t("psx.subtitle"));
        let was = self.tab;
        ui::tabs(ui, &mut self.tab, &[
            (Tab::Overview, t.t("psx.tab.overview")), (Tab::System, t.t("psx.tab.system")), (Tab::Apps, t.t("psx.tab.apps")), (Tab::Disk, t.t("psx.tab.disk")), (Tab::Network, t.t("psx.tab.network")), (Tab::Maintenance, t.t("psx.tab.maintenance")),
            (Tab::Custom, t.t("psx.tab.custom")),
        ]);
        if was != self.tab && !self.task.running() {
            self.msg = None;
        }
        crate::message(ui, &self.msg);
        match self.tab {
            Tab::Overview => self.overview(ui, t),
            Tab::Custom => self.custom(ui, t),
            _ => self.tools(ui, t),
        }
        self.questions(ui.ctx(), t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scripts_only_from_inside_the_folder() {
        let b = std::env::temp_dir().join(format!("dh-scripts-{}", std::process::id()));
        std::fs::create_dir_all(b.join("root").join("a")).unwrap();
        std::fs::create_dir_all(b.join("out")).unwrap();
        for f in ["root/x.ps1", "root/a/y.PS1", "root/z.txt", "out/evil.ps1"] {
            std::fs::write(b.join(f), "1").unwrap();
        }
        let ok = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(b.join("root").join("j")).arg(b.join("out")).output().unwrap();
        assert!(ok.status.success());
        assert_eq!(scripts(&b.join("root")).len(), 2);
        std::fs::remove_dir(b.join("root").join("j")).unwrap();
        std::fs::remove_dir_all(b).unwrap();
    }
    #[test]
    fn snippets_from_the_electron_edition() {
        let l = import(br#"{"snippets":[{"id":"1","name":"a","code":"dir"},{"name":"b","script":"ls"},{"name":"","code":"x"}]}"#);
        assert_eq!(l.iter().map(|s| s.code.as_str()).collect::<Vec<_>>(), ["dir", "ls"]);
        assert!(import(b"x").is_empty());
    }
    #[test]
    fn a_tool_can_be_opened_by_name() {
        use dh_core::Page as _;
        let mut p = Page::default();
        p.open_tab("openPorts");
        assert_eq!((p.tab, p.current().id.as_str()), (Tab::Network, "openPorts"));
    }
    #[test]
    fn a_script_not_saved_is_only_replaced_after_asking() {
        let mut p = Page { snippets: Some(vec![Snippet { name: "a".into(), code: "dir".into() }]), ..Page::default() };
        p.load("a".into(), "dir".into());
        p.load(String::new(), "ls".into()); // nothing was typed yet
        assert!(p.ask.is_none() && p.code == "ls" && p.name.is_empty());
        p.code = "my own".into();
        p.load("a".into(), "dir".into());
        assert!(matches!(&p.ask, Some(Ask::Load(n, _)) if n == "a") && p.code == "my own");
        p.ask = None;
        p.code = "dir".into(); // the same as in the list
        p.load(String::new(), String::new());
        assert!(p.ask.is_none() && p.code.is_empty());
    }
}
