//! PowerShell screen: policy, DarkOS scripts, ready-made tools, the hosts file and the user's own scripts.
use crate::pieces::{self, Card, card, many};
use crate::pstools::{self, Out, TOOLS, Tool, Values};
use crate::{Msg, Task, hosts, wifi, winget};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, nav, settings, sys};
use eframe::egui::{self, Color32, RichText, Ui, Vec2};
use egui_extras::{Column, TableBuilder};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// A table that only draws the visible rows. `cell` gives the text and its colour, `copy` is the word of the right click.
fn grid(ui: &mut Ui, copy: &str, id: &str, head: &[&str], widths: &[f32], rows: usize, height: f32, cell: impl Fn(usize, usize) -> (String, Color32)) {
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
                    l.context_menu(|ui| if ui.button(copy).clicked() {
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
    /// This is DarkOS, or was: its folder of scripts is here.
    root: bool,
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
    Overview { root: script_root().is_dir(), policies, scripts, pwsh }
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
    Tool(&'static Tool),
    Script(PathBuf, String),
    Custom,
    Hosts(String),
    Upgrade(Option<String>),
    /// Name and text that take the place of a script not saved yet.
    Load(String, String),
    /// Unsaved edits of the hosts file go: to a copy, or back to the file.
    HostsText(Option<String>),
    /// The script kept under this name is not the one in the editor and goes: the new list, and whether the editor is in it.
    Lose(String, Vec<Snippet>, bool),
}

enum Finished {
    Tool(Result<Out, String>),
    Code(Result<i32, String>),
    Upgrade(Result<String, String>),
}

/// What a window of Windows was opened for.
enum Pick {
    Field(&'static str, String, PathBuf),
    Start(PathBuf),
    Export(PathBuf),
}

#[derive(Default)]
struct HostsEditor {
    text: String,
    saved: String,
    backups: Vec<PathBuf>,
    edit: bool,
    /// Address and names, as they were when the editing ended.
    entries: Vec<(String, String)>,
}
impl HostsEditor {
    fn read() -> Result<Self, String> {
        let text = hosts::read()?.text;
        let mut h = Self { saved: text.clone(), text, backups: hosts::backups(), ..Default::default() };
        h.look();
        Ok(h)
    }
    fn look(&mut self) {
        self.entries = hosts::entries(&self.text).map(|(ip, n)| (ip.to_string(), n.join(" "))).collect();
    }
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
enum View {
    #[default]
    Home,
    /// A tool by its id.
    Tool(&'static str),
    Editor,
}

#[derive(Default)]
pub struct Page {
    view: View,
    over: Option<Overview>,
    over_job: Job<Overview>,
    values: HashMap<&'static str, Values>,
    task: Task<Finished>,
    /// Tool the result belongs to, "script" or "custom".
    shown: &'static str,
    /// `task` only reads a list: it may be cut when nobody looks at it any more. An installation may not.
    reads: bool,
    /// The tool that was read last and with which values: the page reads again when they change.
    ran: Option<(&'static str, Values)>,
    rows: Vec<Map<String, Value>>,
    visible: Vec<usize>,
    filter: String,
    /// It ended and found nothing.
    none: bool,
    file: Option<PathBuf>,
    ask: Option<Ask>,
    pick: ui::Ask<Pick>,
    keys: HashMap<String, Result<String, String>>,
    key_job: Job<(String, Result<String, String>)>,
    hosts: Option<Result<HostsEditor, String>>,
    hosts_job: Job<Result<HostsEditor, String>>,
    backup_job: Job<Result<String, String>>,
    export_job: Job<(bool, String)>,
    code: String,
    /// `code` as it was loaded: until it differs there is nothing to lose.
    loaded: String,
    read_job: Job<Result<String, String>>,
    /// None until they are read.
    snippets: Option<Vec<Snippet>>,
    list_job: Job<Vec<Snippet>>,
    name: String,
    /// The own script runs with the rights of DarkHub.
    admin: bool,
    use_pwsh: bool,
    folder: String,
    profile: bool,
    open_job: Job<Result<(), String>>,
    msg: Msg,
}

fn word(t: &I18n, key: String, fallback: &str) -> String {
    let s = t.t(&key);
    if s == key { fallback.into() } else { s.into() }
}

fn tool(id: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|x| x.id == id)
}
fn tool_name(t: &I18n, x: &Tool) -> String {
    word(t, format!("psx.tool.{}.name", x.id), &x.name)
}
/// Icon and what it is for, short enough for a card.
fn about<'a>(t: &'a I18n, id: &str) -> (&'static str, &'a str) {
    match id {
        "sysinfo" => ("Monitor", t.tx("Windows, peças e discos em uma lista", "Windows, parts and disks in one list")),
        "startupItems" => ("Rocket", t.tx("O que abre junto com o Windows", "What opens with Windows")),
        "scheduledTasks" => ("Calendar", t.tx("O que o Windows roda em hora marcada", "What Windows runs on a schedule")),
        "services" => ("Settings2", t.tx("O que trabalha em segundo plano", "What works in the background")),
        "eventLog" => ("AlertTriangle", t.tx("O que deu errado nas últimas horas", "What went wrong in the last hours")),
        "envVars" => ("Brackets", t.tx("PATH, TEMP e todas as outras", "PATH, TEMP and all the others")),
        "installedApps" => ("LayoutGrid", t.tx("Versão, editor e tamanho de cada um", "Version, publisher and size of each one")),
        "wingetUpgrades" => ("RefreshCw", t.tx("Quem tem versão mais nova", "Which ones have a newer version")),
        "diskHealth" => ("HardDrive", t.tx("Temperatura, desgaste e erros", "Temperature, wear and errors")),
        "largeFiles" => ("Treemap", t.tx("O que mais ocupa uma pasta", "What takes up most of a folder")),
        "duplicates" => ("Copy", t.tx("Arquivos iguais, conferidos por dentro", "Equal files, compared by content")),
        "cleanOldFiles" => ("Eraser", t.tx("Manda para a Lixeira o que ficou parado", "Sends what sat still to the Recycle Bin")),
        "openPorts" => ("Plug", t.tx("Que programa está ouvindo a rede", "Which program listens to the network")),
        "wifiProfiles" => ("Wifi", t.tx("Redes salvas e a senha de cada uma", "Saved networks and their passwords")),
        "hosts" => ("Globe", t.tx("Endereços que este PC resolve sozinho", "Addresses that this PC resolves itself")),
        "updateHistory" => ("History", t.tx("O que o Windows Update instalou, ou não", "What Windows Update installed, or not")),
        "sfc" => ("ShieldCheck", t.tx("Confere e repara os arquivos do Windows", "Checks and repairs the files of Windows")),
        "dism" => ("LifeBuoy", t.tx("Confere e repara a imagem do Windows", "Checks and repairs the image of Windows")),
        "batteryReport" => ("Battery", t.tx("Capacidade, ciclos e histórico", "Capacity, cycles and history")),
        "energyReport" => ("Zap", t.tx("O que gasta energia sem precisar", "What wastes energy")),
        _ => ("Terminal", ""),
    }
}
const AREAS: [(&str, fn() -> Color32); 5] = [("system", || P.teal), ("apps", || P.sky), ("disk", || P.peach), ("network", || P.lime), ("maintenance", || P.rose)];
fn tint(x: &Tool) -> Color32 {
    AREAS.iter().find(|a| a.0 == x.category).map_or(P.teal, |a| a.1())
}
/// Lists that are read as soon as they open: quick, and they change nothing.
fn at_once(id: &str) -> bool {
    ["sysinfo", "startupItems", "scheduledTasks", "services", "eventLog", "envVars", "installedApps", "wingetUpgrades", "diskHealth", "openPorts", "wifiProfiles", "updateHistory"].contains(&id)
}
/// Its own line filter does the same for every column of the result.
fn in_form(p: &pstools::Param) -> bool {
    p.key != "filter" && p.key != "process"
}
/// The defaults of a tool, ready to run: the person changes the folder when it is another one.
fn ready(x: &Tool) -> Values {
    let mut v = x.defaults();
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    for p in x.params.iter().filter(|p| p.default == "") {
        match p.kind.as_str() {
            "folder" => _ = v.insert(p.key.clone(), home.clone().into()),
            "savePath" => _ = v.insert(p.key.clone(), format!(r"{home}\Downloads\{}.html", x.id).into()),
            _ => {}
        }
    }
    v
}

impl Page {
    #[cfg(test)]
    pub fn type_code(&mut self, s: &str) {
        self.code = s.into();
    }

    /// Puts a script in the editor; asks first when the text there is not kept anywhere.
    fn load(&mut self, name: String, code: String) {
        if self.code.trim().is_empty() || self.code == self.loaded || self.snippets.iter().flatten().any(|s| s.code == self.code) {
            self.put(name, code);
        } else {
            self.ask = Some(Ask::Load(name, code));
        }
    }
    fn put(&mut self, name: String, code: String) {
        (self.name, self.loaded, self.code, self.view) = (name, code.clone(), code, View::Editor);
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
    fn go(&mut self, ui: &Ui, to: View) {
        self.view = to;
        self.keys.clear();
        self.key_job = Job::default(); // one still being read must not show up later
        if !self.task.running() {
            self.msg = None;
        }
        pieces::to_top(ui);
    }

    // ---- the first view

    fn home(&mut self, ui: &mut Ui, t: &I18n) {
        self.running(ui, t);
        let three = [
            ("Terminal", P.teal, t.tx("Terminal", "Terminal"), t.tx("Com os direitos da sua conta", "With the rights of your account")),
            ("ShieldAlert", P.peach, t.tx("Terminal como administrador", "Terminal as administrator"), t.tx("Acesso total: cuidado com o que cola aqui", "Full access: careful with what you paste")),
            ("Code", P.sky, t.tx("Seu script", "Your script"), t.tx("Escreva, guarde e rode aqui mesmo", "Write it, keep it and run it right here")),
        ];
        let mut hit = None;
        ui::grid(ui, 230.0, 3, |ui, n| {
            let (icon, tint, name, line) = three[n];
            if card(ui, Card { tall: 112.0, ..Card::new(icon, tint, name, line) }).clicked() {
                hit = Some(n);
            }
        });
        let pwsh = self.over.as_ref().and_then(|o| o.pwsh.clone());
        match hit {
            Some(2) => self.go(ui, View::Editor),
            Some(n) => {
                let exe = pwsh.clone().filter(|_| self.use_pwsh).unwrap_or_else(|| PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default()).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
                let (folder, profile) = (self.folder.trim().to_string(), self.profile);
                self.msg = None;
                self.open_job.start(ui.ctx(), move || terminal(&exe, &folder, profile, n == 1));
            }
            None => {}
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let l = ui.label(RichText::new(t.tx("Abre em", "Opens in")).size(12.5).color(P.muted));
            ui.add(egui::TextEdit::singleline(&mut self.folder).hint_text(t.tx("sua pasta de usuário", "your user folder")).desired_width(210.0)).labelled_by(l.id);
            if ui::icon_button(ui, "FolderOpen", t.tx("Escolher a pasta", "Choose the folder")).clicked() {
                self.pick.open(ui.ctx(), |d| d.pick_folder().map(Pick::Start));
            }
            if pwsh.is_some() {
                ui::choice(ui, &mut self.use_pwsh, false, "5.1").on_hover_text("Windows PowerShell 5.1");
                ui::choice(ui, &mut self.use_pwsh, true, "7").on_hover_text("PowerShell 7");
            }
            ui::check(ui, &mut self.profile, t.tx("Com o meu perfil", "With my profile")).on_hover_text(t.t("psx.term.profile"));
        });
        let mut open = None;
        for (area, tint) in AREAS {
            ui.add_space(8.0);
            ui::section(ui, t.t(&format!("psx.tab.{area}")));
            let l: Vec<&'static Tool> = TOOLS.iter().filter(|x| x.category == area).collect();
            ui::grid(ui, 290.0, l.len(), |ui, n| {
                let (icon, line) = about(t, &l[n].id);
                if card(ui, Card::new(icon, tint(), &tool_name(t, l[n]), line)).clicked() {
                    open = Some(l[n].id.as_str());
                }
            });
        }
        if let Some(id) = open {
            self.go(ui, View::Tool(id));
        }
        self.scripts(ui, t);
    }

    /// The maintenance scripts that come with DarkOS. On another Windows there is no such folder and nothing is shown.
    fn scripts(&mut self, ui: &mut Ui, t: &I18n) {
        let Some(o) = self.over.as_ref().filter(|o| o.root) else { return };
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui::section(ui, t.t("pstools.scripts.title"));
            ui::tip(ui, t.t("pstools.scripts.hint"));
        });
        let l = match &o.scripts {
            Err(e) => return ui::notice(ui, P.bad, &format!("{} {}", t.t("pstools.scripts.error"), crate::explain(t, e))),
            Ok(l) => l,
        };
        if l.is_empty() {
            ui::help(ui, t.t("pstools.scripts.none"));
            return;
        }
        let (mut read, mut run) = (None, None);
        pieces::group(ui, |ui| for s in l {
            let name = s.path.file_name().unwrap_or_default().to_string_lossy();
            let r = ui::row(ui, &s.path, &format!("{}: {name}", t.tx("Ler", "Read")), false, 44.0, |ui| {
                ui::at_right(ui, |ui| {
                    if ui::icon_button(ui, "Play", &format!("{} {name}", t.t("pstools.scripts.run"))).clicked() {
                        run = Some(Ask::Script(s.path.clone(), s.signature.clone()));
                    }
                    ui::badge(ui, &word(t, format!("pstools.sig.{}", s.signature), &s.signature), match s.signature.as_str() { "Valid" => P.ok, "HashMismatch" => P.bad, _ => P.muted });
                });
                ui::glyph(ui, "FileCode", P.teal, 28.0);
                ui.add_space(4.0);
                ui::lines(ui, &name, "");
            });
            if r.on_hover_text(t.tx("Clique para ler no editor", "Click to read it in the editor")).clicked() {
                read = Some(s.path.clone());
            }
        });
        if let Some(p) = read {
            self.read_job.start(ui.ctx(), move || script_text(&p));
        }
        if run.is_some() && !self.task.running() {
            self.ask = run;
        }
        if self.shown == "script" {
            self.output(ui, t);
        }
    }

    /// What is still working, wherever the person went meanwhile.
    fn running(&mut self, ui: &mut Ui, t: &I18n) {
        let here = match self.view { View::Tool(id) => id, View::Editor => "custom", View::Home => "script" };
        if !self.task.running() || self.shown == here {
            return;
        }
        let (name, icon, to) = match tool(self.shown) {
            Some(x) => (tool_name(t, x), about(t, &x.id).0, View::Tool(&x.id)),
            None => (t.tx("Script", "Script").into(), "Code", if self.shown == "custom" { View::Editor } else { View::Home }),
        };
        if pieces::alert(ui, icon, P.corona, &format!("{name}: {}", t.t("psx.running")), &self.task.last(), "Eye", t.tx("Ver", "See")) {
            self.go(ui, to);
        }
    }

    fn policy(&self, ui: &mut Ui, t: &I18n) {
        match self.over.as_ref().map(|o| &o.policies) {
            None => _ = ui::spinner(ui),
            Some(Err(_)) => {}
            Some(Ok(l)) => {
                let now = pstools::effective(l);
                let key = if now == "Bypass" { "Unrestricted" } else { &now };
                let mut s = word(t, format!("pstools.policy.explain{key}"), &now);
                s += "\n\n";
                s += t.tx("Ela vale para scripts que você abre fora daqui. Neste PC:", "It applies to scripts that you open outside of here. On this PC:");
                l.iter().for_each(|(scope, p)| s += &format!("\n{scope}: {p}"));
                ui::tip(ui, &s);
                ui::badge(ui, &now, P.soft);
                ui.label(RichText::new(t.tx("Política de scripts", "Script policy")).size(12.0).color(P.muted));
            }
        }
    }

    // ---- one tool

    fn output(&mut self, ui: &mut Ui, t: &I18n) {
        if self.task.live.is_none() {
            return;
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.set_min_height(32.0);
            ui::section(ui, t.t("psx.custom.output"));
            if self.task.running() {
                ui::spinner(ui);
            }
            ui::at_right(ui, |ui| if self.task.running() {
                if ui::act(ui, "StopFill", t.t("psx.custom.stop"), true).clicked() {
                    self.task.stop();
                }
            } else if ui::icon_button(ui, "Copy", t.t("psx.result.copy")).clicked() && let Some(l) = &self.task.live {
                let s = l.text.lock().map(|t| t.1.iter().cloned().collect::<Vec<_>>().join("\r\n")).unwrap_or_default();
                ui.ctx().copy_text(s);
            });
        });
        ui::card(ui, |ui| self.task.log(ui, "ps-out", 320.0));
    }

    /// The fields of a tool, as many beside each other as fit.
    fn fields(&mut self, ui: &mut Ui, t: &I18n, x: &'static Tool, l: &[&'static pstools::Param], bad: &[(String, &'static str)]) {
        let v = self.values.get_mut(x.id.as_str()).expect("filled by the caller");
        ui::grid(ui, 270.0, l.len(), |ui, n| {
            let p = l[n];
            let name = word(t, format!("psx.param.{}.{}", x.id, p.key), &p.label);
            let cur = v.entry(p.key.clone()).or_insert_with(|| p.default.clone());
            ui.set_min_height(54.0);
            if p.kind == "bool" {
                ui.add_space(24.0);
                let mut on = cur.as_bool().unwrap_or(false);
                if ui::check(ui, &mut on, name).changed() {
                    *cur = on.into();
                }
                return;
            }
            ui.spacing_mut().item_spacing.y = 4.0;
            let why = bad.iter().find(|b| b.0 == p.key).map(|b| t.t(&format!("psx.err.{}", b.1)).replace("{min}", &p.min.unwrap_or(0).to_string()).replace("{max}", &p.max.map_or(String::new(), |m| m.to_string())));
            let label = ui.add(egui::Label::new(RichText::new(why.as_deref().unwrap_or(&name)).size(12.0).color(if why.is_some() { P.warn } else { P.muted })).truncate());
            ui.horizontal(|ui| match p.kind.as_str() {
                "number" => {
                    let mut n = cur.as_i64().unwrap_or(0);
                    if ui.add(egui::DragValue::new(&mut n).range(p.min.unwrap_or(0)..=p.max.unwrap_or(i64::MAX))).labelled_by(label.id).changed() {
                        *cur = n.into();
                    }
                }
                "select" => {
                    let of = |o: &pstools::Choice| word(t, format!("psx.opt.{}.{}.{}", x.id, p.key, o.value), &o.label);
                    let mut s = cur.as_str().unwrap_or("").to_string();
                    let text = p.options.iter().find(|o| o.value == s).map(of).unwrap_or_default();
                    let wide = ui.available_width().min(280.0);
                    let combo = ui::combo((&x.id, &p.key)).width(wide).truncate().selected_text(text).show_ui(ui, |ui| for o in &p.options {
                        ui::choice(ui, &mut s, o.value.clone(), of(o));
                    });
                    crate::named(&combo.response, &name);
                    *cur = s.into();
                }
                kind => {
                    let mut s = cur.as_str().unwrap_or("").to_string();
                    let picks = kind == "folder" || kind == "savePath";
                    let wide = ui.available_width() - if picks { 40.0 } else { 0.0 };
                    if ui.add(egui::TextEdit::singleline(&mut s).desired_width(wide)).labelled_by(label.id).changed() {
                        *cur = s.into();
                    }
                    if picks && ui::icon_button(ui, "FolderOpen", &format!("{}: {name}", t.t("psx.form.choose"))).clicked() {
                        let (folder, id, key) = (kind == "folder", x.id.as_str(), p.key.clone());
                        self.pick.open(ui.ctx(), move |d| {
                            if folder { d.pick_folder() } else { d.add_filter("HTML", &["html"]).set_file_name(format!("{id}.html")).save_file() }.map(|f| Pick::Field(id, key, f))
                        });
                    }
                }
            });
        });
    }

    fn tool(&mut self, ui: &mut Ui, t: &I18n, x: &'static Tool) {
        let quick = at_once(&x.id);
        let busy = self.task.running();
        let mine = self.shown == x.id;
        let mut again = false;
        if pieces::inner(ui, t.tx("Voltar às ferramentas", "Back to the tools"), &tool_name(t, x), &if x.id == "hosts" { t.tx("Endereços que este PC resolve sozinho. Salvar guarda uma cópia antes.", "Addresses that this PC resolves itself. Saving keeps a copy first.").into() } else { word(t, format!("psx.tool.{}.desc", x.id), &x.desc) }, |ui| {
            if quick {
                again = ui::again(ui, t, busy && mine);
            }
        }) {
            return self.go(ui, View::Home);
        }
        self.running(ui, t);
        if x.id == "hosts" {
            crate::message(ui, &self.msg);
            return self.hosts(ui, t);
        }
        let bad = pstools::check(x, self.values.entry(&x.id).or_insert_with(|| ready(x)));
        let l: Vec<&'static pstools::Param> = x.params.iter().filter(|p| in_form(p)).collect();
        if quick {
            if !l.is_empty() {
                self.fields(ui, t, x, &l, &bad);
            }
            // it reads by itself when it opens and after each change, once nobody holds a control any more
            let now = &self.values[x.id.as_str()];
            let old = self.ran.as_ref().is_none_or(|r| r.0 != x.id || r.1 != *now);
            let still = !ui.input(|i| i.pointer.any_down()) && !ui.ctx().egui_wants_keyboard_input();
            if bad.is_empty() && (again || old && still) {
                if !busy {
                    self.run(ui.ctx(), x);
                } else if self.reads {
                    self.task.stop(); // the list that nobody looks at any more
                }
            }
        } else {
            ui::card(ui, |ui| {
                if !l.is_empty() {
                    self.fields(ui, t, x, &l, &bad);
                    ui.add_space(4.0);
                }
                let changes = x.changes(&self.values[x.id.as_str()]);
                ui.horizontal(|ui| {
                    if ui::go(ui, "Play", t.t(if changes { "psx.runChanges" } else { "psx.run" }), bad.is_empty() && !busy).clicked() {
                        self.msg = None;
                        if changes { self.ask = Some(Ask::Tool(x)) } else { self.run(ui.ctx(), x) }
                    }
                    if self.values[x.id.as_str()] != ready(x) && ui::act(ui, "RotateCcw", t.t("psx.reset"), true).clicked() {
                        self.values.insert(&x.id, ready(x));
                    }
                    ui::badge(ui, t.t(if changes { "psx.badge.changes" } else { "psx.badge.readOnly" }), if changes { P.warn } else { P.muted });
                });
            });
        }
        if !mine {
            return;
        }
        ui.add_space(4.0);
        crate::message(ui, &self.msg);
        if let Some(f) = self.file.clone() {
            ui.horizontal(|ui| {
                if ui::act(ui, "Eye", t.t("psx.result.open"), true).clicked() {
                    sys::open_path(&f);
                }
                if ui::act(ui, "FolderOpen", t.t("psx.result.reveal"), true).clicked() {
                    sys::show_in_folder(&f);
                }
            });
        }
        if self.none && !busy {
            let (icon, title, text) = match x.id.as_str() {
                "wingetUpgrades" => ("Check", t.tx("Todos os programas estão em dia", "Every program is up to date"), t.tx("O winget não achou versão mais nova de nenhum deles.", "winget found no newer version of any of them.")),
                "wifiProfiles" => ("Wifi", t.tx("Nenhuma rede Wi-Fi salva", "No saved Wi-Fi network"), t.tx("Quando este PC se conectar a uma, ela aparece aqui.", "When this PC connects to one, it shows up here.")),
                "eventLog" => ("Check", t.tx("Nada deu errado nesse período", "Nothing went wrong in this period"), t.tx("Aumente as horas ou escolha outro log para olhar mais longe.", "Raise the hours or choose another log to look further.")),
                _ => (about(t, &x.id).0, t.tx("Nada para mostrar", "Nothing to show"), t.t("psx.result.empty")),
            };
            return ui::empty(ui, icon, title, text, |_| {});
        }
        // installing, winget says how far it is
        let installs = busy && !self.reads;
        let talks = matches!(x.id.as_str(), "sfc" | "dism" | "batteryReport" | "energyReport") || x.id == "wingetUpgrades" && (installs || self.rows.is_empty()) && !self.task.last().is_empty();
        if talks {
            self.output(ui, t);
        } else if busy && self.rows.is_empty() {
            if !quick {
                ui.horizontal(|ui| {
                    ui::spinner(ui);
                    ui.label(t.tx("Lendo a pasta. As grandes demoram.", "Reading the folder. Large ones take a while."));
                    if ui::act(ui, "StopFill", t.t("psx.custom.stop"), true).clicked() {
                        self.task.stop();
                    }
                });
            }
            ui::waiting(ui, t, None, 7, 26.0);
        }
        self.table(ui, t, x);
    }

    fn run(&mut self, ctx: &egui::Context, x: &'static Tool) {
        if self.task.running() {
            return;
        }
        (self.shown, self.file, self.none, self.reads) = (&x.id, None, false, at_once(&x.id));
        self.rows.clear();
        self.visible.clear();
        self.filter.clear();
        self.keys.clear();
        let v = self.values.get(x.id.as_str()).cloned().unwrap_or_else(|| ready(x));
        self.ran = Some((&x.id, v.clone()));
        self.task.start(ctx, move |l| Finished::Tool(pstools::run(x, &v, l)));
    }

    fn table(&mut self, ui: &mut Ui, t: &I18n, x: &'static Tool) {
        if self.rows.is_empty() {
            return;
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui::search(ui, &mut self.filter, t.t("psx.result.filter"), 240.0).changed() {
                let q = self.filter.trim().to_lowercase();
                self.visible = (0..self.rows.len()).filter(|i| q.is_empty() || self.rows[*i].values().any(|v| pstools::cell(v).to_lowercase().contains(&q))).collect();
            }
            ui.label(RichText::new(many(self.visible.len(), t.tx("1 linha", "1 row"), t.tx("{n} linhas", "{n} rows"))).size(12.5).color(P.muted));
            ui::at_right(ui, |ui| {
                if x.id == "wingetUpgrades" && ui::go(ui, "Download", t.t("psx.winget.upgradeAll"), !self.task.running()).clicked() {
                    self.ask = Some(Ask::Upgrade(None));
                }
                if ui::act(ui, "Upload", t.t("psx.result.export"), true).on_hover_text("CSV, JSON, TXT").clicked() {
                    let name = format!("{}.csv", x.id);
                    self.pick.open(ui.ctx(), move |d| d.add_filter("CSV", &["csv"]).add_filter("JSON", &["json"]).add_filter("TXT", &["txt"]).set_file_name(name).save_file().map(Pick::Export));
                }
                if ui::icon_button(ui, "Copy", t.t("psx.result.copy")).clicked() {
                    ui.ctx().copy_text(pstools::plain(&self.picked()));
                }
            });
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
        // down to the end of the window
        let tall = (ui.clip_rect().bottom() - ui.cursor().top() - 60.0).max(300.0);
        ui::card(ui, |ui| grid(ui, t.t("psx.result.copy"), &x.id, &head, &widths, self.visible.len(), tall, |i, c| {
            let v = self.rows[self.visible[i]].get(cols[c]).cloned().unwrap_or_default();
            let bad = cols[c] == "Result" && v == "Failed" || cols[c] == "Health" && v != "Healthy";
            (pstools::cell(&v), if bad { P.bad } else { P.text })
        }));
    }

    fn picked(&self) -> Vec<Map<String, Value>> {
        self.visible.iter().map(|i| self.rows[*i].clone()).collect()
    }

    fn export(&mut self, ctx: &egui::Context, t: &I18n, f: PathBuf) {
        let r = self.picked();
        let (good, bad) = (t.t("psx.result.exported").to_string(), t.t("psx.result.exportFail").to_string());
        self.export_job.start(ctx, move || {
        let text = match f.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase().as_str() {
            "json" => serde_json::to_string_pretty(&r).unwrap_or_default(),
            "txt" => pstools::plain(&r),
            _ => pstools::csv(&r),
        };
        match std::fs::write(&f, text) {
            Ok(()) => (true, format!("{good} {}", f.display())),
            Err(e) => (false, format!("{bad} {e}")),
        }
        });
    }

    /// Lists with something to do in each line.
    fn actions(&mut self, ui: &mut Ui, t: &I18n, x: &'static Tool) {
        let busy = self.task.running();
        pieces::group(ui, |ui| for i in self.visible.clone() {
            let r = &self.rows[i];
            let s = |k: &str| r.get(k).map(pstools::cell).unwrap_or_default();
            let (name, id) = (s("Name"), s("Id"));
            if x.id == "wingetUpgrades" {
                ui::row(ui, i, &name, false, 50.0, |ui| {
                    ui::at_right(ui, |ui| {
                        if ui::act(ui, "Download", t.t("psx.winget.upgrade"), !busy).clicked() {
                            self.ask = Some(Ask::Upgrade(Some(id.clone())));
                        }
                        ui.label(RichText::new(s("Available")).font(theme::mono(12.5)).color(P.ok));
                        ui::icon(ui, "ArrowRight", 12.0, P.muted);
                        ui.label(RichText::new(s("Version")).font(theme::mono(12.5)).color(P.muted));
                    });
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(32.0), egui::Sense::hover());
                    pieces::face(ui, None, &name, r);
                    ui.add_space(4.0);
                    ui::lines(ui, &name, &id);
                });
                continue;
            }
            let d = [s("Authentication"), s("Encryption"), s("ConnectionMode")].join(" · ");
            let key = self.keys.get(&name).cloned();
            let r = ui::row(ui, i, &format!("{name}: {}", t.t(if key.is_some() { "psx.wifi.hide" } else { "psx.wifi.reveal" })), key.is_some(), 50.0, |ui| {
                ui::at_right(ui, |ui| {
                    ui::icon(ui, if key.is_some() { "EyeOff" } else { "Eye" }, 16.0, P.soft);
                    match &key {
                        Some(Ok(k)) => {
                            if ui::icon_button(ui, "Copy", t.t("psx.result.copy")).clicked() {
                                ui.ctx().copy_text(k.clone());
                            }
                            ui.label(RichText::new(if k.is_empty() { t.tx("rede sem senha", "network without a password") } else { k }).font(theme::mono(13.0)).color(P.strong));
                        }
                        Some(Err(e)) => _ = ui.label(RichText::new(if e == "protected" { t.tx("O Windows não deixou ler esta senha.", "Windows did not let this password be read.").into() } else { format!("{} {e}", t.t("psx.wifi.fail")) }).size(12.5).color(P.warn)),
                        None => _ = ui.label(RichText::new("••••••••").font(theme::mono(13.0)).color(P.faint)),
                    }
                });
                ui::glyph(ui, "Wifi", tint(x), 32.0);
                ui.add_space(4.0);
                ui::lines(ui, &name, &d);
            });
            if r.clicked() && self.keys.remove(&name).is_none() && !self.key_job.running() {
                self.key_job.start(ui.ctx(), move || {
                    let r = wifi::key(&name);
                    (name, r)
                });
            }
        });
    }

    fn hosts(&mut self, ui: &mut Ui, t: &I18n) {
        if self.hosts.is_none() && !self.hosts_job.running() {
            self.hosts_job.start(ui.ctx(), HostsEditor::read);
        }
        let busy = self.task.running();
        let h = match &mut self.hosts {
            None => {
                ui::waiting(ui, t, None, 6, 26.0);
                return;
            }
            Some(Err(e)) => {
                let e = e.clone();
                if ui::waiting(ui, t, Some(&e), 0, 0.0) {
                    self.hosts = None;
                }
                return;
            }
            Some(Ok(h)) => h,
        };
        let mut to = None;
        ui.horizontal(|ui| {
            if h.edit {
                if ui::go(ui, "Save", t.t("psx.hosts.save"), h.text != h.saved && !busy).clicked() {
                    self.ask = Some(Ask::Hosts(h.text.clone()));
                }
                if ui::act(ui, "Eye", t.tx("Ver a lista", "See the list"), true).clicked() {
                    h.edit = false;
                    h.look();
                }
            } else if ui::go(ui, "Edit3", t.t("psx.hosts.edit"), true).clicked() {
                h.edit = true;
            }
            if h.text != h.saved {
                ui::badge(ui, t.tx("Não salvo", "Not saved"), P.warn);
            }
            ui::at_right(ui, |ui| {
                if ui::icon_button(ui, "RefreshCw", t.t("psx.hosts.reload")).clicked() {
                    to = Some(None);
                }
                if !h.backups.is_empty() {
                    let combo = ui::combo("hosts-bak").width(150.0).selected_text(t.t("psx.hosts.backups")).show_ui(ui, |ui| for b in &h.backups {
                        if ui::pick(ui, false, b.file_stem().unwrap_or_default().to_string_lossy()).clicked() {
                            let b = b.clone();
                            self.backup_job.start(ui.ctx(), move || hosts::read_backup(&b));
                        }
                    });
                    crate::named(&combo.response, t.t("psx.hosts.backups"));
                }
            });
        });
        ui.add_space(4.0);
        let tall = (ui.clip_rect().bottom() - ui.cursor().top() - 60.0).max(300.0);
        if h.edit {
            egui::ScrollArea::vertical().max_height(tall).show(ui, |ui| {
                let r = ui.add(egui::TextEdit::multiline(&mut h.text).code_editor().desired_width(f32::INFINITY).desired_rows(18));
                r.ctx.accesskit_node_builder(r.id, |n| n.set_label(t.t("psx.hosts.editor")));
            });
        } else if h.entries.is_empty() {
            ui::empty(ui, "Globe", t.tx("Nenhum endereço aqui", "No address here"), t.t("psx.hosts.empty"), |_| {});
        } else {
            let l = &h.entries;
            ui::card(ui, |ui| grid(ui, t.t("psx.result.copy"), "hosts", &["IP", t.t("psx.hosts.names")], &[160.0, 600.0], l.len(), tall, |i, c| (if c == 0 { l[i].0.clone() } else { l[i].1.clone() }, P.text)));
        }
        let edited = h.text != h.saved;
        if let Some(Ok(r)) = self.backup_job.poll() {
            match r {
                Ok(s) => to = Some(Some(s)),
                Err(e) => self.msg = Some((false, e)),
            }
        }
        if let Some(to) = to {
            if edited { self.ask = Some(Ask::HostsText(to)) } else { self.hosts_text(to, t) }
        }
    }

    // ---- the person's own scripts

    fn editor(&mut self, ui: &mut Ui, t: &I18n) {
        if pieces::inner(ui, t.tx("Voltar às ferramentas", "Back to the tools"), t.tx("Seu script", "Your script"), t.tx("Rode só o que você entende ou em que confia", "Run only what you understand or trust"), |ui| {
            if ui::act(ui, "FolderOpen", t.tx("Abrir arquivo", "Open a file"), true).clicked() {
                self.pick.open(ui.ctx(), |d| d.add_filter("PowerShell", &["ps1", "txt"]).pick_file().map(|f| Pick::Field("", String::new(), f)));
            }
        }) {
            return self.go(ui, View::Home);
        }
        self.running(ui, t);
        let list = self.snippets.clone().unwrap_or_default();
        let (mut save, mut open) = (None, None);
        if !list.is_empty() {
            ui.horizontal_wrapped(|ui| for s in &list {
                if ui::pick(ui, s.name == self.name, (ui::icon_image("FileCode", 14.0, P.soft), &s.name)).clicked() {
                    open = Some((s.name.clone(), s.code.clone()));
                }
            });
            ui.add_space(4.0);
        }
        if let Some((n, c)) = open {
            self.load(n, c);
        }
        // the whole window is for writing, until there is an answer to read below
        let free = ui.clip_rect().bottom() - ui.cursor().top() - 90.0;
        let tall = if self.shown == "custom" { 260.0 } else { free.max(260.0) };
        let row = ui.text_style_height(&egui::TextStyle::Monospace).max(1.0);
        egui::ScrollArea::vertical().id_salt("ps-code").max_height(tall).show(ui, |ui| {
            let r = ui.add(egui::TextEdit::multiline(&mut self.code).code_editor().desired_width(f32::INFINITY).desired_rows(((tall - 20.0) / row) as usize).hint_text("Get-Process | Sort-Object CPU -Descending | Select-Object -First 10"));
            r.ctx.accesskit_node_builder(r.id, |n| n.set_label(t.t("psx.custom.editor")));
        });
        let long = self.code.chars().count() > 200_000;
        if long {
            ui::notice(ui, P.warn, t.t("psx.err.length"));
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui::go(ui, "Play", t.t("psx.run"), !self.code.trim().is_empty() && !long && !self.task.running()).clicked() {
                self.ask = Some(Ask::Custom);
            }
            ui::switch(ui, &mut self.admin, t.t("psx.custom.elevated"));
            ui.label(RichText::new(t.tx("Como administrador", "As administrator")).size(12.5).color(if self.admin { P.warn } else { P.soft }));
            if self.over.as_ref().is_some_and(|o| o.pwsh.is_some()) {
                ui.add_space(6.0);
                ui::choice(ui, &mut self.use_pwsh, false, "5.1").on_hover_text("Windows PowerShell 5.1");
                ui::choice(ui, &mut self.use_pwsh, true, "7").on_hover_text("PowerShell 7");
            }
            ui.add_space(10.0);
            let field = ui.add(egui::TextEdit::singleline(&mut self.name).hint_text(t.tx("Nome para guardar", "Name to keep it")).desired_width(170.0));
            field.ctx.accesskit_node_builder(field.id, |n| n.set_label(t.tx("Nome para guardar", "Name to keep it")));
            let name = self.name.trim().to_string();
            let old = list.iter().find(|s| s.name == name);
            let same = old.is_some_and(|s| s.code == self.code);
            if ui::act(ui, "Save", t.tx("Guardar", "Keep"), self.snippets.is_some() && !same && !name.is_empty() && !self.code.trim().is_empty() && (old.is_some() || list.len() < 200)).clicked() {
                let mut l = list.clone();
                l.retain(|s| s.name != name);
                l.push(Snippet { name: name.clone(), code: self.code.clone() });
                l.sort_by_key(|s| s.name.to_lowercase());
                save = Some((l, true));
            }
            if old.is_some() && ui::icon_button(ui, "Trash2", t.tx("Tirar da lista", "Take off the list")).clicked() {
                let mut l = list.clone();
                l.retain(|s| s.name != name);
                save = Some((l, false));
            }
            if !self.code.is_empty() && ui::icon_button(ui, "Eraser", t.t("psx.custom.clear")).clicked() {
                self.load(String::new(), String::new());
            }
        });
        if let Some((l, keep)) = save {
            let name = self.name.trim().to_string();
            if self.loses(&name, keep) { self.ask = Some(Ask::Lose(name, l, keep)) } else { self.store(t, l, keep) }
        }
        crate::message(ui, &self.msg);
        if self.shown == "custom" {
            self.output(ui, t);
        }
    }

    /// Is the script kept under this name another one than the text in the editor? `keep`: the text takes its place, which is
    /// no surprise when it came from there.
    fn loses(&self, name: &str, keep: bool) -> bool {
        self.snippets.iter().flatten().any(|s| s.name == name && s.code != self.code && !(keep && s.code == self.loaded))
    }
    /// The new list goes to the disk. `keep`: the text in the editor is in it now; if not, only the editor has it.
    fn store(&mut self, t: &I18n, l: Vec<Snippet>, keep: bool) {
        self.msg = Some(match settings::save("ps-snippets", &l) {
            Ok(()) => {
                self.loaded = if keep { self.code.clone() } else { String::new() };
                self.snippets = Some(l);
                (true, t.tx("Lista de scripts salva.", "Script list saved.").into())
            }
            Err(e) => (false, e.to_string()),
        });
    }

    fn questions(&mut self, ctx: &egui::Context, t: &I18n) {
        let Some(a) = self.ask.take() else { return };
        let (q, text, go) = match &a {
            Ask::Tool(x) => {
                let v = self.values.get(x.id.as_str()).cloned().unwrap_or_default();
                let l: Vec<String> = x.params.iter().filter_map(|p| Some(format!("{}: {}", word(t, format!("psx.param.{}.{}", x.id, p.key), &p.label), pstools::cell(v.get(&p.key)?)))).collect();
                (t.t("psx.confirm.changesTitle"), format!("{}\n\n{}", tool_name(t, x), l.join("\n")), t.t("psx.confirm.run"))
            }
            Ask::Script(p, sig) => (t.t("pstools.confirm.title"), format!("{}\n\n{}", p.display(), t.t(if sig == "Valid" { "pstools.confirm.signed" } else { "pstools.confirm.unsigned" })), t.t("pstools.scripts.run")),
            Ask::Custom => {
                let n = self.code.lines().count();
                let first: String = self.code.lines().take(12).collect::<Vec<_>>().join("\n").chars().take(700).collect();
                (t.t(if self.admin { "psx.custom.confirmElevated" } else { "psx.custom.confirm" }), format!("{}\n\n{first}", many(n, t.tx("1 linha", "1 line"), t.tx("{n} linhas", "{n} lines"))), t.t("psx.confirm.run"))
            }
            Ask::Hosts(new) => {
                let (add, del) = hosts::diff(self.hosts.as_ref().and_then(|h| h.as_ref().ok()).map_or("", |h| &h.saved), new);
                let show = |sign: &str, l: &[String]| l.iter().take(10).map(|x| format!("{sign} {x}")).collect::<Vec<_>>().join("\n") + if l.len() > 10 { "\n..." } else { "" };
                (t.t("psx.hosts.confirmTitle"), format!("{}\n+{}  -{}\n\n{}\n{}", t.t("psx.hosts.confirmBody"), add.len(), del.len(), show("+", &add), show("-", &del)), t.t("psx.hosts.confirmSave"))
            }
            Ask::Load(..) => (t.tx("Descartar o script do editor?", "Discard the script in the editor?"), t.tx("O texto que está no editor não foi salvo na sua lista e vai se perder.", "The text in the editor was not saved to your list and will be lost.").into(), t.tx("Descartar", "Discard")),
            Ask::HostsText(_) => (t.tx("Descartar a edição do arquivo hosts?", "Discard the edit of the hosts file?"), t.tx("O que você mudou aqui ainda não foi salvo e vai se perder.", "What you changed here was not saved yet and will be lost.").into(), t.tx("Descartar", "Discard")),
            Ask::Lose(name, _, keep) => (t.tx("Perder o script guardado?", "Lose the script that was kept?"), t.tx("O que está guardado com o nome \"{x}\" é diferente do texto do editor e não pode ser recuperado.", "What is kept under the name \"{x}\" is not the text in the editor and cannot be brought back.").replace("{x}", name), if *keep { t.tx("Substituir", "Replace") } else { t.tx("Tirar da lista", "Take off the list") }),
            Ask::Upgrade(id) => (t.t("psx.winget.upgrade"), format!("{}\n\n{}", id.as_deref().unwrap_or(t.t("psx.winget.upgradeAll")), t.tx("O winget baixa e instala em silêncio, aceitando os termos do programa. Se ele estiver aberto, pode ser fechado.", "winget downloads and installs silently, accepting the program's terms. If it is open, it may be closed.")), t.t("psx.winget.upgrade")),
        };
        match ui::confirm(ctx, t, "ps-ask", q, &text, go) {
            None => self.ask = Some(a),
            Some(false) => {}
            Some(true) => {
                self.msg = None;
                match a {
                    Ask::Tool(x) => self.run(ctx, x),
                    Ask::Script(p, _) => {
                        (self.shown, self.reads) = ("script", false);
                        self.task.start(ctx, move |l| Finished::Code(run_file(&p, l)));
                    }
                    Ask::Custom => {
                        (self.shown, self.reads) = ("custom", false);
                        let code = self.code.clone();
                        let admin = self.admin;
                        let pwsh = self.over.as_ref().and_then(|o| o.pwsh.clone()).filter(|_| self.use_pwsh);
                        self.task.start(ctx, move |l| Finished::Code(pstools::custom(&code, pwsh.as_deref(), admin, l)));
                    }
                    Ask::Hosts(new) => {
                        let ok = t.t("psx.hosts.saved").to_string();
                        let old = self.hosts.as_ref().and_then(|h| h.as_ref().ok()).map(|h| h.saved.clone()).unwrap_or_default();
                        (self.shown, self.reads) = ("hosts", false);
                        self.task.start(ctx, move |_| {
                            let _busy = dh_core::proc::Busy::new("a gravação do arquivo hosts", "the saving of the hosts file");
                            Finished::Upgrade(hosts::change(|now| if now.text == old { check_hosts(&new).map(|()| new) } else { Err("changed".into()) }).map(|()| ok))
                        });
                    }
                    Ask::Load(name, code) => self.put(name, code),
                    Ask::HostsText(to) => self.hosts_text(to, t),
                    Ask::Lose(_, l, keep) => self.store(t, l, keep),
                    Ask::Upgrade(id) => {
                        (self.shown, self.reads) = ("wingetUpgrades", false);
                        let (some, left) = (t.t("maint.sum.wingetInstalled").to_string(), t.tx("continua desatualizado", "is still out of date").to_string());
                        self.task.start(ctx, move |l| Finished::Upgrade(upgrade(id, l, &some, &left)));
                    }
                }
            }
        }
    }
}

/// A script as PowerShell reads it: the ISE and Notepad save them in UTF-16, in UTF-8 with a mark, or in the letters of this Windows.
fn script_text(f: &Path) -> Result<String, String> {
    if std::fs::metadata(f).is_ok_and(|m| m.len() > 4 << 20) {
        return Err("too-long".into());
    }
    std::fs::read(f).map(decode).map_err(|e| e.to_string())
}
fn decode(b: Vec<u8>) -> String {
    use windows::Win32::Globalization::{CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};
    let wide = |b: &[u8], one: fn([u8; 2]) -> u16| String::from_utf16_lossy(&b.chunks_exact(2).map(|c| one([c[0], c[1]])).collect::<Vec<_>>());
    match b.as_slice() {
        [0xff, 0xfe, r @ ..] => return wide(r, u16::from_le_bytes),
        [0xfe, 0xff, r @ ..] => return wide(r, u16::from_be_bytes),
        _ => {}
    }
    String::from_utf8(settings::no_bom(&b).to_vec()).unwrap_or_else(|e| {
        let mut u = vec![0u16; e.as_bytes().len()];
        let n = unsafe { MultiByteToWideChar(CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), e.as_bytes(), Some(&mut u)) };
        String::from_utf16_lossy(&u[..n.max(0) as usize])
    })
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
    pstools::custom(&code, None, true, l)
}

/// In its own window, with the rights of the person or as administrator.
fn terminal(exe: &Path, folder: &str, profile: bool, admin: bool) -> Result<(), String> {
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
    if admin || !sys::elevated() {
        c.creation_flags(0x10).spawn().map(|_| ()).map_err(|e| e.to_string()) // 0x10: its own window
    } else {
        dh_core::user::launch(&mut c).map(|_| ()).map_err(|e| e.to_string())
    }
}

impl dh_core::Page for Page {
    fn hidden(&mut self, _: &mut Cx) {
        self.keys.clear(); // a Wi-Fi password does not stay on screen for the next visit
        self.key_job = Job::default();
    }

    fn open_tab(&mut self, s: &str) {
        self.view = match s {
            "custom" => View::Editor,
            id => tool(id).map_or(View::Home, |x| View::Tool(&x.id)),
        };
    }

    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        let long = self.task.running() && !self.reads;
        long.then(|| (tool(self.shown).map_or_else(|| t.tx("Script rodando", "Script running").into(), |x| tool_name(t, x)), P.corona))
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        self.listen(ui.ctx(), t);
        if self.over.is_none() && !self.over_job.running() {
            self.over_job.start(ui.ctx(), overview);
            self.list_job.start(ui.ctx(), snippets);
        }
        if self.view != View::Home && self.ask.is_none() && pieces::goes_back(ui) {
            self.go(ui, View::Home);
        }
        match self.view {
            View::Home => {
                ui::page(ui, nav::name(t, "powershell"), nav::about(t, "powershell"), |ui| self.policy(ui, t));
                crate::message(ui, &self.msg);
                self.home(ui, t);
            }
            View::Editor => self.editor(ui, t),
            View::Tool(id) => self.tool(ui, t, tool(id).unwrap_or(&TOOLS[0])),
        }
        self.questions(ui.ctx(), t);
    }
}

impl Page {
    /// What the threads and the windows of Windows answered.
    fn listen(&mut self, ctx: &egui::Context, t: &I18n) {
        if let Some(Ok(o)) = self.over_job.poll() {
            self.over = Some(o);
        }
        if let Some(r) = self.list_job.poll() {
            self.snippets = r.ok();
        }
        if let Some(r) = self.hosts_job.poll() {
            self.hosts = Some(r.unwrap_or_else(|()| Err(crate::explain(t, ""))));
        }
        if let Some(Ok((n, r))) = self.key_job.poll() {
            self.keys.insert(n, r);
        }
        if let Some(Ok(Err(e))) = self.open_job.poll() {
            self.msg = Some((false, crate::explain(t, &e)));
        }
        match self.read_job.poll() {
            Some(Ok(Ok(c))) => self.load(String::new(), c),
            Some(Ok(Err(e))) => self.msg = Some((false, if e == "too-long" { t.t("psx.err.length").into() } else { e })),
            _ => {}
        }
        match self.export_job.poll() {
            Some(Ok(m)) => self.msg = Some(m),
            Some(Err(())) => self.msg = Some((false, crate::explain(t, ""))),
            None => {}
        }
        match self.pick.poll() {
            Some(Pick::Start(d)) => self.folder = d.display().to_string(),
            Some(Pick::Export(f)) => self.export(ctx, t, f),
            Some(Pick::Field("", _, f)) => self.read_job.start(ctx, move || script_text(&f)),
            Some(Pick::Field(id, key, f)) => _ = tool(id).map(|x| self.values.entry(id).or_insert_with(|| ready(x)).insert(key, f.display().to_string().into())),
            None => {}
        }
        let Some(r) = self.task.poll() else { return };
        self.msg = match r {
            Err(()) => Some((false, crate::explain(t, ""))),
            Ok(Finished::Tool(Ok(Out::Table(r)))) => {
                self.visible = (0..r.len()).collect();
                self.rows = r;
                self.none = self.rows.is_empty();
                self.msg.take()
            }
            Ok(Finished::Tool(Ok(Out::Text))) => Some((true, t.tx("Terminou. Leia o resultado abaixo.", "Finished. Read the result below.").into())),
            Ok(Finished::Tool(Ok(Out::File(f)))) => {
                let s = format!("{} {}", t.t("psx.result.exported"), f.display());
                self.file = Some(f);
                Some((true, s))
            }
            // a list that was left for another one: nobody asks how it ended
            Ok(Finished::Tool(Err(e))) if e == "cancelled" && self.reads => {
                self.ran = None;
                None
            }
            Ok(Finished::Code(Ok(c))) => Some((c == 0, format!("{} {c}.", t.t("psx.custom.exit")))),
            Ok(Finished::Upgrade(Ok(s))) => {
                if self.shown == "hosts" { self.hosts = None } else { self.ran = None } // read again
                Some((true, s))
            }
            Ok(Finished::Upgrade(Err(e))) if e == "changed" => Some((false, t.tx("O arquivo hosts mudou enquanto você editava. Recarregue e faça a edição de novo.", "The hosts file changed while you were editing. Reload it and make the edit again.").into())),
            Ok(Finished::Tool(Err(e)) | Finished::Code(Err(e)) | Finished::Upgrade(Err(e))) => Some((false, pstools::explain(t, &e))),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scripts_are_read_in_any_of_their_encodings() {
        let text = "Write-Host 'ação'";
        let wide = |mark: [u8; 2], f: fn(u16) -> [u8; 2]| [mark.to_vec(), text.encode_utf16().flat_map(f).collect()].concat();
        for b in [text.as_bytes().to_vec(), [b"\xef\xbb\xbf", text.as_bytes()].concat(), wide([0xff, 0xfe], u16::to_le_bytes), wide([0xfe, 0xff], u16::to_be_bytes)] {
            assert_eq!(decode(b), text);
        }
        assert!(decode(b"Write-Host 'a\xe7\xe3o'".to_vec()).starts_with("Write-Host 'a"), "the letters of an old Windows");
    }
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
        assert_eq!(p.view, View::Tool("openPorts"));
        p.open_tab("network");
        assert_eq!(p.view, View::Home);
    }
    #[test]
    fn every_tool_has_its_card_and_opens_ready_to_run() {
        let t = I18n::new(dh_core::i18n::Lang::Pt);
        for x in TOOLS.iter() {
            let (icon, line) = about(&t, &x.id);
            assert!(icon != "Terminal" && !line.is_empty() && AREAS.iter().any(|a| a.0 == x.category), "{}", x.id);
            assert!(pstools::check(x, &ready(x)).is_empty(), "{}", x.id);
            // what reads by itself never changes anything
            assert!(!at_once(&x.id) || x.mutating_when.is_none() && !x.admin, "{}", x.id);
        }
    }
    #[test]
    fn a_kept_script_is_only_lost_after_asking() {
        let mut p = Page { snippets: Some(vec![Snippet { name: "a".into(), code: "dir".into() }]), ..Page::default() };
        p.code = "ls".into();
        assert!(p.loses("a", true) && p.loses("a", false) && !p.loses("b", true), "another one under the same name");
        p.put("a".into(), "dir".into());
        assert!(!p.loses("a", true) && !p.loses("a", false), "the text is still in the editor");
        p.code = "dir /s".into();
        assert!(!p.loses("a", true) && p.loses("a", false), "its own new text takes its place; taken off, the old one is gone");
    }
    /// Upgrading a program shows the list of upgrades, and is not a list that can be cut.
    #[test]
    fn an_installation_is_not_cut_by_another_list() {
        use dh_core::Page as _;
        let t = I18n::new(dh_core::i18n::Lang::Pt);
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let mut p = Page { shown: "wingetUpgrades", ..Page::default() };
        p.task.start(&egui::Context::default(), move |_| {
            let _ = rx.recv();
            Finished::Upgrade(Ok(String::new()))
        });
        p.view = View::Tool("services");
        let ctx = egui::Context::default();
        let stopped = |p: &Page| p.task.live.as_ref().is_some_and(|l| l.stop.load(std::sync::atomic::Ordering::Relaxed));
        let draw = |p: &mut Page| for _ in 0..3 {
            ctx.run_ui(Default::default(), |ui| p.tool(ui, &t, tool("services").unwrap())).textures_delta.clear();
        };
        draw(&mut p);
        assert!(!stopped(&p) && p.badge(&t).is_some());
        p.reads = true;
        draw(&mut p);
        assert!(stopped(&p) && p.badge(&t).is_none(), "a list that nobody looks at is");
        drop(tx);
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
