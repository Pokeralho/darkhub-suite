//! The other tools of the Optimizer: apps, programs, processes, Defender, repairs of Windows, DNS and the card of each program.
use crate::about::tx;
use crate::apps::{self, Program};
use crate::catalog::catalog;
use crate::icon::Icons;
use crate::optimizer_page::{Ask, OptimizerPage, group, group_head, line, names, small};
use crate::work::{Act, reason, why};
use crate::{defender, dns, maint, wintools};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, motion, sys};
use eframe::egui::{self, Color32, FontId, Rect, RichText, Role, Sense, TextureId, Ui, Vec2, WidgetInfo, pos2, vec2};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use windows::Win32::System::Threading::{NORMAL_PRIORITY_CLASS, PROCESS_CREATION_FLAGS, REALTIME_PRIORITY_CLASS};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Apps,
    Programs,
    Processes,
    Defender,
    Windows,
    Dns,
    Gpus,
}

impl Tool {
    pub const ALL: [Tool; 7] = [Tool::Apps, Tool::Programs, Tool::Processes, Tool::Defender, Tool::Windows, Tool::Dns, Tool::Gpus];
    /// The ones that are not inside an area.
    pub const HOME: [Tool; 5] = [Tool::Apps, Tool::Programs, Tool::Processes, Tool::Defender, Tool::Windows];
    /// For links from other pages.
    pub fn ids(self) -> &'static [&'static str] {
        match self {
            Tool::Apps => &["apps", "debloat"],
            Tool::Programs => &["programs", "uninstaller"],
            Tool::Processes => &["processes", "priority"],
            Tool::Defender => &["defender"],
            Tool::Windows => &["windows", "repair"],
            Tool::Dns => &["dns"],
            Tool::Gpus => &["gpus"],
        }
    }
    pub fn name(self, t: &I18n) -> &'static str {
        match self {
            Tool::Apps => t.tx("Apps do Windows", "Windows apps"),
            Tool::Programs => t.tx("Programas", "Programs"),
            Tool::Processes => t.tx("Prioridade", "Priority"),
            Tool::Defender => "Defender",
            Tool::Windows => t.tx("Reparar o Windows", "Repair Windows"),
            Tool::Dns => "DNS",
            Tool::Gpus => t.tx("Placa de cada programa", "Card of each program"),
        }
    }
    pub fn line(self, t: &I18n) -> &'static str {
        match self {
            Tool::Apps => t.tx("Tirar o que veio junto", "Remove the extras"),
            Tool::Programs => t.tx("Desinstalar sem sobras", "Uninstall cleanly"),
            Tool::Processes => t.tx("Quem passa na frente", "Who goes first"),
            Tool::Defender => t.tx("O antivírus do Windows", "The antivirus of Windows"),
            Tool::Windows => t.tx("Update e painéis", "Update and panels"),
            Tool::Dns => t.tx("Medir e trocar quem acha os sites", "Measure and change who finds the sites"),
            Tool::Gpus => t.tx("Para PC com mais de uma placa de vídeo", "For a PC with more than one graphics card"),
        }
    }
    pub fn icon(self) -> &'static str {
        match self {
            Tool::Apps => "LayoutGrid",
            Tool::Programs => "Package",
            Tool::Processes => "Activity",
            Tool::Defender => "Shield",
            Tool::Windows => "Wrench",
            Tool::Dns => "Globe",
            Tool::Gpus => "MonitorCog",
        }
    }
    pub fn tint(self) -> Color32 {
        match self {
            Tool::Apps | Tool::Defender => P.rose,
            Tool::Programs | Tool::Windows => P.teal,
            Tool::Processes => P.sky,
            Tool::Dns => P.lime,
            Tool::Gpus => P.violet,
        }
    }
    /// Words people type for it, in both languages.
    pub fn words(self) -> &'static str {
        match self {
            Tool::Apps => "bloatware debloat aplicativos remover desinstalar copilot onedrive cortana solitaire xbox uninstall remove apps store loja",
            Tool::Programs => "programa desinstalar desinstalador remover aplicativo uninstall uninstaller remove program leftovers sobras",
            Tool::Processes => "processo processos prioridade cpu alta tempo real process priority high real time",
            Tool::Defender => "antivirus defender protecao tempo real virus seguranca protection real time security",
            Tool::Windows => "reparar consertar arrumar repair fix windows update atualizacao winget edge bitlocker autologon login recursos features wsl hyper-v hyperv sandbox directplay net framework openssh ssh nfs painel paineis control panel",
            Tool::Dns => "dns cloudflare google quad9 opendns adguard servidor server lento internet benchmark",
            Tool::Gpus => "gpu placa de video graphics card notebook laptop integrada dedicada integrated dedicated",
        }
    }
}

/// Read on another thread the first time it is shown and again after each change; the old value stays meanwhile.
struct Lazy<T> {
    job: Job<Result<T, String>>,
    value: Option<Result<T, String>>,
    stale: bool,
}
impl<T> Default for Lazy<T> {
    fn default() -> Self {
        Self { job: Job::default(), value: None, stale: true }
    }
}
impl<T: Send + 'static> Lazy<T> {
    /// On every frame that shows `value`.
    fn keep(&mut self, ctx: &egui::Context, read: impl FnOnce() -> Result<T, String> + Send + 'static) {
        if let Some(v) = self.job.poll() {
            self.value = Some(v.unwrap_or_else(|()| Err("DarkHub failed".into())));
        }
        if self.stale && !self.job.running() {
            self.stale = false;
            self.job.start(ctx, read);
        }
    }
    fn get(&self) -> Option<&T> {
        self.value.as_ref()?.as_ref().ok()
    }
    /// Instead of what is not there yet: its shape, or why it could not be read (`failed` before it) and a way to try again.
    fn wait(&mut self, ui: &mut Ui, t: &I18n, failed: &str, rows: usize, tall: f32) {
        let e = self.value.as_ref().and_then(|v| v.as_ref().err()).map(|e| if failed.is_empty() { reason(t, e) } else { format!("{failed}: {}", why(t, e)) });
        if ui::waiting(ui, t, e.as_deref(), rows, tall) {
            *self = Self::default(); // its shape again, while it is read again
        }
    }
}

#[derive(Default)]
pub struct Tools {
    apps: Lazy<HashSet<&'static str>>,
    picked: BTreeSet<&'static str>,
    programs: Lazy<Vec<Program>>,
    /// The process whose priority is open, and the priority of each one of the list.
    process: Option<u32>,
    classes: Lazy<HashMap<u32, PROCESS_CREATION_FLAGS>>,
    pids: Vec<u32>,
    /// The order the processes were in, while the mouse is over them.
    order: Vec<u32>,
    over: bool,
    /// And whether DarkHub brought it back.
    defender: Lazy<(defender::Status, bool)>,
    features: Lazy<HashMap<&'static str, wintools::Feature>>,
    update: Job<Result<Vec<wintools::Finding>, String>>,
    findings: Option<Result<Vec<wintools::Finding>, String>>,
    /// A panel of Windows did not open.
    panel: Option<(&'static str, String)>,
    opening: Job<(&'static str, Result<(), String>)>,
    dns: Lazy<Option<dns::State>>,
    bench: Job<Vec<Option<f64>>>,
    speeds: Vec<Option<f64>>,
    custom: (String, String),
    gpus: Lazy<Vec<(String, u32, bool)>>,
    pick: ui::Ask<PathBuf>,
    icons: RefCell<Icons>,
}

impl Tools {
    /// Something may have changed: read again when it is shown.
    pub fn stale(&mut self) {
        (self.apps.stale, self.programs.stale, self.classes.stale, self.defender.stale, self.features.stale, self.dns.stale, self.gpus.stale) = (true, true, true, true, true, true, true);
        self.picked.clear();
        // what was wrong with Windows Update may be right now
        (self.findings, self.panel) = (None, None);
    }
}

/// The first letter in a hue of its own, for what has no icon: read faster than with the same icon on every line.
fn letter(ui: &mut Ui, name: &str, size: f32) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    letter_at(ui, name, r);
}
/// The icon a program brings, from `Icons::get`; its letter when it has none.
fn face(ui: &mut Ui, icon: Option<Option<TextureId>>, name: &str, size: f32) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if let Some(None) = icon {
        return letter_at(ui, name, r);
    }
    ui.painter().rect(r, r.height() * 0.3, P.raised.gamma_multiply(0.7), egui::Stroke::new(1.0, P.line), egui::StrokeKind::Inside);
    if let Some(Some(t)) = icon {
        let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        ui.painter().image(t, Rect::from_center_size(r.center(), Vec2::splat(24.0)), all, Color32::WHITE);
    }
}
fn letter_at(ui: &Ui, name: &str, r: Rect) {
    let hues = [P.teal, P.sky, P.violet, P.peach, P.rose, P.lime];
    let tint = hues[name.bytes().fold(0usize, |h, b| h.wrapping_mul(31).wrapping_add(b.into())) % hues.len()];
    let first: String = name.chars().find(|c| c.is_alphanumeric()).unwrap_or('?').to_uppercase().collect();
    ui.painter().rect(r, r.height() * 0.3, P.bg.lerp_to_gamma(tint, 0.13), egui::Stroke::new(1.0, tint.gamma_multiply(0.35)), egui::StrokeKind::Inside);
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, first, theme::display(r.height() * 0.46), tint);
}

/// The name of an app of the list: Windows' own one, in the language of the window.
fn app_name<'a>(name: &'a str, t: &I18n) -> &'a str {
    match name.split_once(" (") {
        Some((pt, en)) => t.tx(pt, en.trim_end_matches(')')),
        None => name,
    }
}

/// Text of one column of a list, against its right edge.
fn cell(ui: &mut Ui, text: &str, font: FontId, color: Color32, wide: f32) {
    let g = ui::text_in(ui, text, font, color, wide, 1);
    let (r, _) = ui.allocate_exact_size(vec2(wide, 20.0), Sense::hover());
    ui.painter().galley(pos2(r.right() - g.size().x, r.center().y - g.size().y / 2.0), g, color);
}

/// How much something is, in few points: a bar and its number.
fn meter(ui: &mut Ui, share: f32, text: &str, color: Color32) {
    cell(ui, text, theme::mono(12.0), P.soft, 64.0);
    let (r, _) = ui.allocate_exact_size(vec2(78.0, 20.0), Sense::hover());
    let r = Rect::from_center_size(r.center(), vec2(r.width(), 4.0));
    ui.painter().rect_filled(r, 2.0, P.line);
    ui.painter().rect_filled(r.with_max_x(r.left() + r.width() * share.clamp(0.0, 1.0)), 2.0, color);
}

fn chevron(ui: &mut Ui, open: bool) {
    let (r, _) = ui.allocate_exact_size(vec2(14.0, 20.0), Sense::hover());
    let turn = motion::to(ui.ctx(), ui.scope_id().with("turn"), f32::from(u8::from(open)), motion::BASE);
    ui::chevron(ui, r.center(), turn, P.muted);
}

/// Icon and few words of each repair; the whole text of what it does comes in its question.
fn repair(id: &str) -> (&'static str, [&'static str; 2]) {
    match id {
        "resetWindowsUpdate" => ("RefreshCw", tx("Quando uma atualização trava ou dá erro", "When an update is stuck or fails")),
        "repairWinget" => ("Package", tx("Quando o winget some ou não responde", "When winget is gone or does not answer")),
        "cleanupComponentStore" => ("HardDrive", tx("Libera espaço; leva de 5 a 30 minutos", "Frees space; takes 5 to 30 minutes")),
        "autologon" => ("Key", tx("Liga o PC e entra sem digitar a senha", "Starts the PC and signs in without the password")),
        "removeEdge" => ("Trash2", tx("Precisa de outro navegador instalado", "Needs another browser installed")),
        "installEdge" => ("Download", tx("Instala de volta, para todos os usuários", "Installs it again, for every user")),
        _ => ("Unlock", tx("Quem tirar o disco do PC consegue ler seus arquivos", "Whoever takes the drive out can read your files")),
    }
}
fn feature(id: &str) -> (&'static str, [&'static str; 2]) {
    match id {
        "wsl" => ("Terminal", tx("Linux dentro do Windows", "Linux inside Windows")),
        "vmplatform" => ("Layers", tx("O WSL 2 precisa dela", "WSL 2 needs it")),
        "hyperv" => ("Server", tx("Máquinas virtuais da Microsoft; pode custar alguns FPS", "Microsoft's virtual machines; may cost a few FPS")),
        "sandbox" => ("Puzzle", tx("Um Windows descartável para testar programas", "A throwaway Windows to try programs in")),
        "netfx3" => ("Archive", tx("Para programas e jogos antigos", "For old programs and games")),
        "legacymedia" => ("Film", tx("DirectPlay para jogos antigos e o Media Player clássico", "DirectPlay for old games and the classic Media Player")),
        "nfs" => ("FolderOpen", tx("Pastas de NAS e de servidores Linux", "Folders of a NAS and of Linux servers")),
        _ => ("Network", tx("Acesso a este PC por terminal, de outro PC", "Terminal access to this PC from another one")),
    }
}
fn panel(id: &str) -> &'static str {
    match id {
        "programs" => "Package",
        "computer" => "Monitor",
        "devices" => "Usb",
        "disks" => "HardDrive",
        "services" => "Layers",
        "events" => "FileText",
        "network" => "Network",
        "power" => "Plug",
        "printers" => "Printer",
        "sound" => "Volume",
        "mouse" => "Mouse",
        "system" => "Settings",
        "datetime" => "Clock",
        "region" => "Globe",
        "firewall" => "Shield",
        "security" => "ShieldCheck",
        "restore" => "History",
        "msconfig" => "Wrench",
        _ => "SlidersHorizontal",
    }
}

impl OptimizerPage {
    pub fn tool(&mut self, ui: &mut Ui, cx: &mut Cx, k: Tool) {
        let t = cx.t;
        match k {
            Tool::Apps => self.windows_apps(ui, t),
            Tool::Programs => self.programs(ui, t),
            Tool::Processes => self.processes(ui, cx),
            Tool::Defender => self.defender(ui, t),
            Tool::Windows => self.repairs(ui, t),
            Tool::Dns => self.dns(ui, t),
            Tool::Gpus => self.gpus(ui, cx),
        }
        self.tools.icons.get_mut().keep(ui.ctx());
    }

    // ---- apps that came with Windows

    fn windows_apps(&mut self, ui: &mut Ui, t: &I18n) {
        let (n, idle) = (self.tools.picked.len(), !self.busy(|a| matches!(a, Act::RemoveApps(_))));
        let mut go = false;
        self.header(ui, t, Tool::Apps.name(t), t.tx("Marque o que você não usa. Se fizer falta, quase tudo volta pela Microsoft Store.", "Mark what you do not use. If you miss it, almost everything returns from the Microsoft Store."), |ui| {
            let text = if n == 0 { t.tx("Remover", "Remove").to_string() } else { format!("{} {n}", t.tx("Remover", "Remove")) };
            go = ui::risk(ui, "Trash2", &text, n > 0 && idle).on_disabled_hover_text(t.tx("Marque ao menos um", "Mark at least one")).clicked();
        });
        self.tools.apps.keep(ui.ctx(), apps::installed_apps);
        let Some(have) = self.tools.apps.get() else {
            return self.tools.apps.wait(ui, t, t.t("optimizer.audit.debloat.loadFail"), 6, 52.0);
        };
        let list: Vec<&'static (String, String)> = catalog().bloatware.iter().filter(|b| have.contains(b.0.as_str())).collect();
        if list.is_empty() {
            return ui::empty(ui, "CheckCircle", t.tx("Nada para tirar", "Nothing to take out"), t.tx("Nenhum dos apps que costumam vir com o Windows está neste PC.", "None of the apps that usually come with Windows is on this PC."), |_| {});
        }
        ui::grid(ui, 236.0, list.len(), |ui, n| {
            let (id, name) = (list[n].0.as_str(), app_name(&list[n].1, t));
            let on = self.tools.picked.contains(id);
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
            resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, name));
            if ui.is_rect_visible(r) {
                let hot = ui::surface(ui, r, &resp, P.rose, on);
                letter_at(ui, name, Rect::from_center_size(pos2(r.left() + 29.0, r.center().y), Vec2::splat(30.0)));
                let g = ui::text_in(ui, name, theme::medium(13.0), P.text, r.width() - 92.0, 1);
                ui.painter().galley(pos2(r.left() + 54.0, r.center().y - g.size().y / 2.0), g, P.text);
                let c = pos2(r.right() - 22.0, r.center().y);
                if on {
                    ui.painter().circle_filled(c, 9.0, P.corona);
                    ui::icon_at(ui, "Check", c, 11.0, P.ink);
                } else {
                    ui.painter().circle_stroke(c, 8.5, egui::Stroke::new(1.0, P.line_strong.lerp_to_gamma(P.soft, hot)));
                }
            }
            if resp.clicked() && !(if on { self.tools.picked.remove(id) } else { self.tools.picked.insert(id) }) {
                debug_assert!(false, "the set and the screen disagree");
            }
        });
        ui.add_space(4.0);
        let gone = (catalog().bloatware.len() - list.len()).to_string();
        ui.label(RichText::new(t.tx("Outros {n} que costumam vir com o Windows não estão neste PC.", "Another {n} that usually come with Windows are not on this PC.").replace("{n}", &gone)).size(12.0).color(P.muted));
        if go {
            let ids: Vec<&'static str> = self.tools.picked.iter().copied().collect();
            let l: Vec<String> = catalog().bloatware.iter().filter(|b| ids.contains(&b.0.as_str())).map(|b| app_name(&b.1, t).to_string()).collect();
            self.ask(Ask {
                question: t.t("optimizer.audit.debloat.confirmTitle").into(),
                text: format!("{}\n\n{}", t.tx("Eles saem para todos os usuários deste PC. Quase todos voltam pela Microsoft Store, menos os que a Microsoft aposentou, e os dados salvos dentro deles podem se perder:", "They go for every user of this PC. Almost all can return from the Microsoft Store, except those Microsoft has retired, and data saved inside them may be lost:"), names(&l, t)),
                go: t.t("optimizer.audit.debloat.confirmBtn").into(),
                acts: vec![Act::RemoveApps(ids)],
            });
        }
    }

    // ---- programs

    fn programs(&mut self, ui: &mut Ui, t: &I18n) {
        let mut query = std::mem::take(&mut self.query);
        self.header(ui, t, Tool::Programs.name(t), t.tx("Abre o desinstalador do programa, confere se ele saiu e mostra o que sobrou.", "Opens the program's uninstaller, checks that it is gone and shows what is left."), |ui| {
            ui::search(ui, &mut query, t.tx("Buscar programa", "Search a program"), 220.0);
        });
        self.query = query;
        let q = self.query.trim().to_lowercase();
        self.tools.programs.keep(ui.ctx(), || Ok(apps::programs()));
        let Some(all) = self.tools.programs.get() else {
            return self.tools.programs.wait(ui, t, "", 8, 48.0);
        };
        let l: Vec<&Program> = all.iter().filter(|p| q.is_empty() || p.name.to_lowercase().contains(&q) || p.publisher.to_lowercase().contains(&q)).collect();
        if l.is_empty() {
            return ui::empty(ui, "Search", t.tx("Nenhum programa com esse nome", "No program by that name"), "", |_| {});
        }
        let mut ask = None;
        group(ui, P.line, |ui| {
            let n = l.len();
            group_head(ui, &if n == 1 { t.tx("1 programa", "1 program").to_string() } else { format!("{n} {}", t.tx("programas", "programs")) }, "", |_| {});
            for p in l {
                let busy = self.busy(|a| matches!(a, Act::Uninstall(x) if x.key == p.key));
                let r = ui::row(ui, &p.key, &format!("{}: {}", t.tx("Desinstalar", "Uninstall"), p.name), false, 48.0, |ui| {
                    ui::at_right(ui, |ui| if busy {
                        ui::spinner(ui);
                    } else if small(ui, t.tx("Desinstalar", "Uninstall"), &p.name).clicked() {
                        ask = Some(p.clone());
                    });
                    face(ui, self.tools.icons.borrow_mut().get(&p.icon, 0), &p.name, 34.0);
                    ui.add_space(4.0);
                    ui::lines(ui, &p.name, &[p.version.as_str(), p.publisher.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ·  "));
                });
                if r.clicked() && !busy {
                    ask = Some(p.clone());
                }
            }
        });
        if let Some(p) = ask {
            self.ask(Ask {
                question: format!("{} {}?", t.tx("Desinstalar", "Uninstall"), p.name),
                text: t.tx("O desinstalador do programa vai abrir; siga as telas dele. O DarkHub não apaga nada por conta própria: se sobrar algo, ele mostra a lista e pergunta.", "The program's uninstaller will open; follow its screens. DarkHub deletes nothing by itself: if something is left, it shows the list and asks.").into(),
                go: t.tx("Desinstalar", "Uninstall").into(),
                acts: vec![Act::Uninstall(p)],
            });
        }
    }

    // ---- priority of the processes

    fn processes(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let mut query = std::mem::take(&mut self.query);
        self.header(ui, t, t.tx("Prioridade dos programas", "Priority of the programs"), t.tx("Escolha quem o processador atende primeiro. Vale até o programa fechar.", "Choose who the processor serves first. It lasts until the program closes."), |ui| {
            ui::search(ui, &mut query, t.tx("Buscar processo", "Search a process"), 220.0);
        });
        self.query = query;
        cx.sensors.list_procs();
        let s = cx.sensors.snapshot();
        if s.procs.is_empty() {
            ui::waiting(ui, t, None, 8, 44.0);
            return;
        }
        let q = self.query.trim().to_lowercase();
        let mut l: Vec<_> = s.procs.iter().filter(|p| p.pid > 4 && (q.is_empty() || p.name.to_lowercase().contains(&q) || p.pid.to_string() == q)).collect();
        l.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.mem.cmp(&a.mem)));
        if self.tools.over || self.tools.process.is_some() {
            // a line that moves away from under the mouse cannot be clicked
            let at: HashMap<u32, usize> = self.tools.order.iter().enumerate().map(|(n, p)| (*p, n)).collect();
            l.sort_by_key(|p| at.get(&p.pid).copied().unwrap_or(usize::MAX));
        }
        self.tools.order = l.iter().map(|p| p.pid).collect();
        if l.is_empty() {
            return ui::empty(ui, "Search", t.tx("Nenhum processo com esse nome", "No process by that name"), "", |_| {});
        }
        let (mut act, mut open) = (None, None);
        let now = self.tools.process;
        let pids: Vec<u32> = s.procs.iter().map(|p| p.pid).collect();
        self.tools.classes.stale |= pids != self.tools.pids;
        self.tools.pids.clone_from(&pids);
        self.tools.classes.keep(ui.ctx(), move || Ok(pids.into_iter().filter_map(|p| Some((p, apps::priority(p)?))).collect()));
        const GAP: f32 = 22.0;
        let all = group(ui, P.line, |ui| {
            // the same cells as the lines below
            let (_, r) = ui.allocate_space(vec2(ui.available_width(), 24.0));
            let mut head = ui.new_child(egui::UiBuilder::new().id_salt("heads").max_rect(r.shrink2(vec2(12.0, 0.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
            for (word, wide) in [("", 14.0), (t.tx("Prioridade", "Priority"), 128.0), ("CPU", 64.0), ("", 78.0), (t.tx("Memória", "Memory"), 84.0)] {
                if word == "CPU" {
                    head.add_space(GAP);
                }
                cell(&mut head, word, FontId::proportional(12.0), P.muted, wide);
            }
            for p in &l {
                let locked = maint::critical(&p.name) || p.name.eq_ignore_ascii_case("explorer.exe");
                let on = now == Some(p.pid);
                let class = self.tools.classes.get().and_then(|l| l.get(&p.pid));
                let level = apps::PRIORITIES.iter().find(|x| Some(&x.1) == class).map_or("", |x| t.tx(x.0[0], x.0[1]));
                let r = ui::row(ui, p.pid, &format!("{} {}", p.name, p.pid), on, 44.0, |ui| {
                    ui::at_right(ui, |ui| {
                        if locked {
                            let r = ui.allocate_exact_size(vec2(14.0, 20.0), Sense::hover()).1;
                            ui::icon_at(ui, "Lock", r.rect.center(), 13.0, P.muted);
                        } else {
                            chevron(ui, on);
                        }
                        let usual = level.is_empty() || class == Some(&NORMAL_PRIORITY_CLASS);
                        cell(ui, level, if usual { FontId::proportional(12.5) } else { theme::medium(12.5) }, if usual { P.muted } else { P.text }, 128.0);
                        ui.add_space(GAP);
                        // the first reading says nothing about the processor
                        if s.procs_cpu { meter(ui, p.cpu / 100.0, &format!("{}%", t.num(p.cpu.into(), 1)), P.sky) } else { meter(ui, 0.0, "--", P.sky) }
                        cell(ui, &t.bytes(p.mem as f64), theme::mono(12.0), P.muted, 84.0);
                    });
                    face(ui, self.tools.icons.borrow_mut().get(&p.name, p.pid), &p.name, 30.0);
                    ui.add_space(4.0);
                    ui::lines(ui, &p.name, &if locked { t.tx("O Windows depende dele: não muda", "Windows depends on it: cannot change").to_string() } else { format!("PID {}", p.pid) });
                });
                if r.clicked() && !locked {
                    open = Some((!on).then_some(p.pid));
                }
                if on {
                    line(ui, "class", 42.0, |ui| {
                        ui.add_space(40.0);
                        if self.busy(|a| matches!(a, Act::Priority(pid, ..) if *pid == p.pid)) {
                            ui::spinner(ui);
                            return;
                        }
                        for (name, to) in apps::PRIORITIES {
                            if ui::pick(ui, class == Some(&to), t.tx(name[0], name[1])).clicked() && class != Some(&to) {
                                act = Some(Act::Priority(p.pid, p.name.clone(), to));
                            }
                        }
                    });
                }
            }
            ui.min_rect()
        });
        self.tools.over = ui.rect_contains_pointer(all);
        if let Some(o) = open {
            self.tools.process = o;
        }
        match act {
            Some(a @ Act::Priority(_, _, REALTIME_PRIORITY_CLASS)) => self.ask(Ask { question: a.name(t) + "?", text: t.t("optimizer.audit.proc.rtBody").into(), go: t.tx("Usar mesmo assim", "Use it anyway").into(), acts: vec![a] }),
            Some(a) => self.push(ui.ctx(), vec![a]),
            None => {}
        }
    }

    // ---- Defender

    fn defender(&mut self, ui: &mut Ui, t: &I18n) {
        let mut open = false;
        self.header(ui, t, "Microsoft Defender", t.tx("O antivírus que vem com o Windows.", "The antivirus that comes with Windows."), |ui| {
            open = ui::act(ui, "ExternalLink", t.t("optimizer.audit.defender.openSecurity"), true).clicked();
        });
        if open {
            sys::open_settings("windowsdefender://threatsettings");
        }
        self.tools.defender.keep(ui.ctx(), || defender::status().map(|s| (s, defender::restored())));
        let Some((s, back)) = self.tools.defender.get().cloned() else {
            if self.tools.defender.value.is_none() {
                ui::skeleton(ui, vec2(ui.available_width(), 104.0));
            }
            return self.tools.defender.wait(ui, t, t.t("optimizer.audit.defender.loadFail"), 3, 48.0);
        };
        let busy = self.busy(|a| matches!(a, Act::Defender(_) | Act::DefenderImage(_)));
        let on = s.realtime == Some(true);
        let aside = !on && !s.other.is_empty();
        let locked = on && s.tamper != Some(false);
        // its services were switched on again, and Windows only starts them with the PC
        let waits = back && !s.removed && !s.running && !aside;
        let (icon, tint, title) = match s.realtime {
            Some(true) => ("ShieldCheck", P.ok, t.tx("Proteção em tempo real ligada", "Real-time protection on")),
            _ if waits => ("Shield", P.warn, t.tx("O Defender volta quando o PC reiniciar", "Defender is back when the PC restarts")),
            _ if aside => ("Shield", P.sky, t.tx("Outro antivírus no comando", "Another antivirus is in charge")),
            Some(false) => ("ShieldAlert", P.bad, t.tx("Proteção em tempo real desligada", "Real-time protection off")),
            None => ("HelpCircle", P.warn, t.tx("O Defender não respondeu", "Defender did not answer")),
        };
        let text = if waits {
            t.tx("Até lá, ninguém verifica os arquivos que chegam.", "Until then, nobody checks the files that arrive.").to_string()
        } else if s.removed && !aside {
            t.tx("Os serviços dele foram desligados neste Windows.", "Its services were switched off in this Windows.").into()
        } else if aside {
            format!("{} {}. {}", t.tx("Quem protege este PC é", "This PC is protected by"), s.other, t.tx("Para usar o Defender, desinstale o outro.", "To use Defender, uninstall the other one."))
        } else if locked {
            t.tx("Para desligar, primeiro desligue a Proteção contra Violações na Segurança do Windows.", "To turn it off, first turn off Tamper Protection in Windows Security.").into()
        } else if on {
            t.tx("Cada arquivo é verificado quando abre.", "Each file is checked when it opens.").into()
        } else {
            t.tx("Ninguém verifica os arquivos que chegam.", "Nobody checks the files that arrive.").into()
        };
        let mut act = None;
        ui::card(ui, |ui| ui.horizontal(|ui| {
            ui.set_min_height(64.0);
            ui::at_right(ui, |ui| if busy {
                ui::spinner(ui);
            } else if waits {
                if ui::go(ui, "Power", t.tx("Reiniciar o Windows", "Restart Windows"), true).clicked() {
                    self.leave = Some(true);
                }
            } else if s.removed {
                if ui::go(ui, "ShieldCheck", t.tx("Trazer de volta", "Bring it back"), true).clicked() {
                    act = Some(Act::DefenderImage(true));
                }
            } else if on {
                if ui::risk(ui, "ShieldAlert", t.tx("Desligar", "Turn off"), defender::refuses(&s, false).is_none()).on_disabled_hover_text(t.t("optimizer.audit.defender.tamperHelp")).clicked() {
                    act = Some(Act::Defender(false));
                }
            } else if !aside && ui::go(ui, "ShieldCheck", t.tx("Ligar a proteção", "Turn protection on"), true).clicked() {
                act = Some(Act::Defender(true));
            });
            ui::glyph(ui, icon, tint, 64.0);
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.add_space(9.0);
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.label(RichText::new(title).font(theme::display(18.0)).color(P.strong));
                ui.add(egui::Label::new(RichText::new(text).size(12.5).color(P.muted)).wrap());
            });
        }));
        ui.add_space(4.0);
        let yes = |v: Option<bool>| match v {
            Some(true) => (t.tx("Ligada", "On"), P.ok),
            Some(false) => (t.tx("Desligada", "Off"), P.warn),
            None => (t.tx("Sem resposta", "No answer"), P.muted),
        };
        group(ui, P.line, |ui| {
            for (icon, name, text, (word, color)) in [
                ("Lock", t.tx("Proteção contra Violações", "Tamper Protection"), t.tx("Impede que programas desliguem o Defender", "Keeps programs from turning Defender off"), yes(s.tamper)),
                ("Activity", t.tx("Serviço do Defender", "Defender service"), t.tx("O que faz a verificação", "What does the checking"), if s.running { (t.tx("Rodando", "Running"), P.ok) } else { (t.tx("Parado", "Stopped"), P.warn) }),
                ("FileText", t.tx("Regra que desliga o Defender", "Rule that turns Defender off"), t.tx("Deixada por este ou por outro programa", "Left by this or another program"), if s.policy { (t.tx("Presente", "Present"), P.warn) } else { (t.tx("Nenhuma", "None"), P.ok) }),
            ] {
                line(ui, name, 52.0, |ui| {
                    ui::at_right(ui, |ui| ui::badge(ui, word, color));
                    ui::glyph(ui, icon, P.rose, 34.0);
                    ui.add_space(4.0);
                    ui::lines(ui, name, text);
                });
            }
            if back && !busy {
                line(ui, "back", 52.0, |ui| {
                    ui::at_right(ui, |ui| if small(ui, t.tx("Desfazer", "Undo"), "Microsoft Defender").clicked() {
                        act = Some(Act::DefenderImage(false));
                    });
                    ui::glyph(ui, "History", P.rose, 34.0);
                    ui.add_space(4.0);
                    ui::lines(ui, t.tx("O DarkHub trouxe o Defender de volta", "DarkHub brought Defender back"), t.tx("Desfazer deixa os serviços dele desligados, como estavam", "Undo leaves its services switched off, as they were"));
                });
            }
        });
        match act {
            Some(a @ Act::DefenderImage(false)) => self.ask(Ask {
                question: t.tx("Desligar o Microsoft Defender de novo?", "Switch Microsoft Defender off again?").into(),
                text: t.tx("Os serviços e as regras dele voltam ao que eram. Depois de reiniciar, este PC fica sem antivírus.", "Its services and rules return to what they were. After a restart, this PC has no antivirus.").into(),
                go: t.tx("Desfazer", "Undo").into(),
                acts: vec![a],
            }),
            Some(a @ Act::DefenderImage(true)) => self.ask(Ask {
                question: t.tx("Trazer o Microsoft Defender de volta?", "Bring Microsoft Defender back?").into(),
                text: t.tx("Os serviços e as regras dele voltam ao padrão do Windows. A proteção começa depois de reiniciar.", "Its services and rules return to the Windows default. Protection starts after a restart.").into(),
                go: t.tx("Trazer de volta", "Bring it back").into(),
                acts: vec![a],
            }),
            Some(a @ Act::Defender(false)) => self.ask(Ask { question: t.t("optimizer.audit.defender.confirmTitle").into(), text: t.tx("Este PC fica sem antivírus até você ligar de novo: ninguém verifica o que você baixa ou abre.", "This PC has no antivirus until you turn it on again: nobody checks what you download or open.").into(), go: t.tx("Desligar", "Turn off").into(), acts: vec![a] }),
            Some(a) => self.push(ui.ctx(), vec![a]),
            None => {}
        }
    }

    // ---- repairs, features and panels of Windows

    fn scripts(&self, ui: &mut Ui, t: &I18n, ids: &[&'static str], ask: &mut Option<Act>) {
        for id in ids {
            let name = t.t(&format!("wintools.action.{id}")).to_string();
            let (icon, text) = repair(id);
            let busy = self.busy(|a| *a == Act::Tool(id));
            let r = ui::row(ui, id, &name, false, 52.0, |ui| {
                ui::at_right(ui, |ui| if busy {
                    ui::spinner(ui);
                } else if small(ui, if *id == "autologon" { t.tx("Abrir", "Open") } else { t.tx("Executar", "Run") }, &name).clicked() {
                    *ask = Some(Act::Tool(id));
                });
                ui::glyph(ui, icon, P.teal, 34.0);
                ui.add_space(4.0);
                ui::lines(ui, &name, t.tx(text[0], text[1]));
            });
            if r.clicked() && !busy {
                *ask = Some(Act::Tool(id));
            }
        }
    }

    fn repairs(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        self.header(ui, t, Tool::Windows.name(t), t.tx("Para quando algo do próprio Windows para de funcionar.", "For when something of Windows itself stops working."), |_| {});
        if let Some(r) = self.tools.update.poll() {
            self.tools.findings = Some(r.unwrap_or_else(|()| Err("DarkHub failed".into())));
        }
        if let Some(Ok((id, r))) = self.tools.opening.poll() {
            self.tools.panel = r.err().map(|e| (id, e));
        }
        let mut ask: Option<Act> = None;
        group(ui, P.line, |ui| {
            line(ui, "diagnose", 58.0, |ui| {
                ui::at_right(ui, |ui| if self.tools.update.running() {
                    ui::spinner(ui);
                } else if ui::act(ui, "FileSearch", t.tx("Descobrir por quê", "Find out why"), true).clicked() {
                    self.tools.findings = None;
                    self.tools.update.start(&ctx, wintools::diagnose_update);
                });
                ui::glyph(ui, "Download", P.teal, 34.0);
                ui.add_space(4.0);
                ui::lines(ui, t.tx("O Windows Update não baixa?", "Windows Update not downloading?"), t.tx("Confere serviços, DNS, portas, relógio e espaço. Só lê, não muda nada.", "Checks services, DNS, ports, clock and space. It only reads and changes nothing."));
            });
            let found = |ui: &mut Ui, icon, color, what: &str, fix: &str| {
                egui::Frame::new().inner_margin(egui::Margin { left: 58, right: 16, top: 3, bottom: 7 }).show(ui, |ui| ui.horizontal_top(|ui| {
                    ui::icon(ui, icon, 16.0, color);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.add(egui::Label::new(RichText::new(what).size(12.5).color(P.text)).wrap());
                        if !fix.is_empty() {
                            ui.add(egui::Label::new(RichText::new(fix).size(12.0).color(P.muted)).wrap());
                        }
                    });
                }));
            };
            match &self.tools.findings {
                None => {}
                Some(Err(e)) => found(ui, "XCircle", P.bad, t.t("wudiag.fail"), &reason(t, e)),
                Some(Ok(f)) if f.is_empty() => found(ui, "CheckCircle", P.ok, t.tx("Nada impede o Windows Update neste PC.", "Nothing blocks Windows Update on this PC."), t.tx("Se ele ainda falhar, use Reiniciar o Windows Update, aqui embaixo.", "If it still fails, use Restart Windows Update, below.")),
                Some(Ok(f)) => for x in f {
                    let fill = |key: String| x.data.iter().fold(t.t(&key).to_string(), |s, (k, v)| s.replace(&format!("{{{k}}}"), v));
                    // the places as this menu calls them
                    let fix = match x.id {
                        "darkhubBlocklist" => t.tx("Em Segurança, desfaça os \"Endereços de ataque\" e tente de novo.", "In Security, undo \"Attack addresses\" and try again.").into(),
                        "space" => t.tx("Libere espaço em Limpeza, ou veja em Mapa de disco o que ocupa mais.", "Free some space in Cleaner, or see in Disk map what takes up the most.").into(),
                        _ => fill(format!("wudiag.{}.fix", x.id)),
                    };
                    found(ui, "AlertTriangle", if x.bad { P.bad } else { P.warn }, &fill(format!("wudiag.{}", x.id)), &fix);
                },
            }
        });
        ui.add_space(4.0);
        group(ui, P.line, |ui| {
            group_head(ui, t.tx("Reparos", "Repairs"), "", |_| {});
            self.scripts(ui, t, &wintools::REPAIRS, &mut ask);
        });
        ui.add_space(4.0);
        self.tools.features.keep(&ctx, wintools::features);
        group(ui, P.line, |ui| {
            group_head(ui, t.t("wintools.features.title"), t.tx("O que faltar é baixado pelo Windows Update", "What is missing is downloaded by Windows Update"), |_| {});
            let failed = matches!(self.tools.features.value, Some(Err(_)));
            if failed {
                self.tools.features.wait(ui, t, t.t("wintools.readFail").trim_end_matches([':', '.']), 0, 0.0);
            }
            for (id, _, _) in &catalog().features {
                use wintools::Feature::*;
                let name = t.t(&format!("wintools.feature.{id}")).to_string();
                let s = self.tools.features.get().and_then(|s| s.get(id.as_str()));
                let (icon, text) = feature(id);
                line(ui, id, 52.0, |ui| {
                    ui::at_right(ui, |ui| match s {
                        None if failed => {}
                        None => _ = ui::skeleton(ui, vec2(36.0, 20.0)),
                        Some(Missing) => _ = ui::badge(ui, t.tx("Não existe nesta edição", "Not in this edition"), P.muted),
                        Some(_) if self.busy(|a| matches!(a, Act::Feature(x, _) if x == id)) => _ = ui::spinner(ui),
                        Some(s) => {
                            let mut on = *s == On;
                            if ui::switch(ui, &mut on, &name).changed() {
                                ask = Some(Act::Feature(id, on));
                            }
                        }
                    });
                    ui::glyph(ui, icon, P.sky, 34.0);
                    ui.add_space(4.0);
                    ui::lines(ui, &name, t.tx(text[0], text[1]));
                });
            }
        });
        ui.add_space(4.0);
        group(ui, P.line, |ui| {
            group_head(ui, t.t("wintools.panels.title"), t.tx("As telas antigas que o Windows 11 escondeu", "The old screens that Windows 11 has hidden"), |_| {});
            if let Some((id, e)) = &self.tools.panel {
                ui::notice(ui, P.bad, &format!("{}: {e}", t.t(&format!("wintools.panel.{id}"))));
            }
            egui::Frame::new().inner_margin(6).show(ui, |ui| ui::grid(ui, 230.0, catalog().panels.len(), |ui, n| {
                let id = catalog().panels[n].0.as_str();
                let key = format!("wintools.panel.{id}");
                let name = t.t(&key);
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
                resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
                let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::FAST);
                ui.painter().rect(r, 9.0, P.raised.gamma_multiply(0.45 + 0.55 * hot), egui::Stroke::new(1.0, if resp.has_focus() { P.corona } else { P.line.lerp_to_gamma(P.line_strong, hot) }), egui::StrokeKind::Inside);
                ui::icon_lit(ui, panel(id), pos2(r.left() + 21.0, r.center().y), 16.0, P.muted.lerp_to_gamma(P.teal, hot), hot);
                let g = ui::text_in(ui, name, FontId::proportional(12.5), P.text, r.width() - 48.0, 1);
                ui.painter().galley(pos2(r.left() + 38.0, r.center().y - g.size().y / 2.0), g, P.text);
                if resp.clicked() {
                    self.tools.opening.start(&ctx, move || (id, wintools::open_panel(id)));
                }
            }));
        });
        ui.add_space(4.0);
        group(ui, P.bad.gamma_multiply(0.45), |ui| {
            group_head(ui, t.tx("Com cuidado", "With care"), t.tx("Mexem na segurança ou tiram algo do Windows", "They touch security or take something out of Windows"), |ui| _ = ui::icon(ui, "AlertTriangle", 15.0, P.bad));
            self.scripts(ui, t, &wintools::ADVANCED, &mut ask);
        });
        if let Some(a) = ask {
            let (key, go) = match &a {
                Act::Feature(id, on) => (format!("wintools.feature.{id}.desc"), if *on { "wintools.enable" } else { "wintools.disable" }),
                Act::Tool(id) => (format!("wintools.action.{id}.desc"), "wintools.run"),
                _ => return,
            };
            self.ask(Ask { question: a.name(t) + "?", text: t.t(&key).into(), go: t.t(go).into(), acts: vec![a] });
        }
    }

    // ---- DNS

    fn dns(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        if let Some(Ok(s)) = self.tools.bench.poll() {
            self.tools.speeds = s;
        }
        let held = self.applied.iter().flatten().any(|a| a == dns::OWNER);
        let (busy, measuring) = (self.busy(|a| matches!(a, Act::Dns(..)) || a.item() == Some(dns::OWNER)), self.tools.bench.running());
        let (mut measure, mut act) = (false, None);
        let again = !self.tools.speeds.is_empty();
        self.header(ui, t, t.tx("DNS mais rápido", "Fastest DNS"), t.tx("O DNS acha o endereço de cada site. Um que responde antes abre páginas antes.", "DNS finds the address of each site. One that answers sooner opens pages sooner."), |ui| {
            if measuring {
                ui::spinner(ui);
                ui.label(RichText::new(t.tx("Perguntando a cada um", "Asking each one")).size(12.5).color(P.muted));
            } else {
                measure = ui::go(ui, "Gauge", if again { t.tx("Medir de novo", "Measure again") } else { t.tx("Medir agora", "Measure now") }, true).clicked();
            }
            if held && ui::act(ui, "Undo2", t.tx("Voltar ao anterior", "Back to the previous one"), !busy).clicked() {
                act = Some(Act::Undo(dns::OWNER.into()));
            }
        });
        if measure {
            self.tools.bench.start(&ctx, dns::benchmark);
        }
        self.tools.dns.keep(&ctx, || Ok(dns::state()));
        if let Some(Err(_)) = self.tools.dns.value {
            return self.tools.dns.wait(ui, t, "", 0, 0.0);
        }
        let state = self.tools.dns.get().cloned();
        let now = state.as_ref().and_then(Option::as_ref);
        group(ui, P.line, |ui| line(ui, "now", 58.0, |ui| {
            ui::at_right(ui, |ui| if busy {
                ui::spinner(ui);
            } else if let Some(s) = now {
                ui::badge(ui, if s.fixed { t.tx("Escolhido", "Chosen") } else { t.tx("Automático", "Automatic") }, if s.fixed { P.ok } else { P.muted });
            });
            ui::glyph(ui, "Globe", P.lime, 34.0);
            ui.add_space(4.0);
            match (&state, now) {
                (None, _) => _ = ui::skeleton(ui, vec2(260.0, 18.0)),
                (_, None) => _ = ui::lines(ui, t.tx("Nenhuma conexão em uso", "No connection in use"), t.tx("Conecte o cabo ou o Wi-Fi para trocar o DNS", "Connect the cable or Wi-Fi to change DNS")),
                (_, Some(s)) => _ = ui::lines(ui, &format!("{} {}", t.tx("Em uso:", "In use:"), s.servers.iter().chain(&s.six).cloned().collect::<Vec<_>>().join(", ")), &s.adapter),
            }
        }));
        if now.is_some_and(|s| s.fixed && !s.six.is_empty() && !s.six_fixed) {
            ui::notice(ui, P.warn, t.tx("O IPv6 desta conexão ainda usa os servidores da sua rede. Cloudflare, Google, Quad9, OpenDNS e AdGuard trocam os dois.", "The IPv6 of this connection still uses the servers of your network. Cloudflare, Google, Quad9, OpenDNS and AdGuard change both."));
        }
        let (list, speeds) = (&catalog().dns, &self.tools.speeds);
        let speed = |i: usize| speeds.get(i).copied().flatten();
        let mut order: Vec<usize> = (0..list.len()).filter(|i| speeds.is_empty() || speed(*i).is_some()).collect();
        order.sort_by(|a, b| speed(*a).unwrap_or(0.0).total_cmp(&speed(*b).unwrap_or(0.0)));
        let slowest = order.last().and_then(|i| speed(*i)).unwrap_or(1.0).max(1.0);
        let missing = list.len() - order.len();
        let mut ask = None;
        ui.add_space(4.0);
        if order.is_empty() {
            ui::notice(ui, P.bad, t.t("optimizer.audit.dns.noneAnswered"));
        } else {
            group(ui, P.line, |ui| {
                let head = if missing == 0 { String::new() } else { format!("{missing} {}", if missing == 1 { t.tx("não respondeu", "did not answer") } else { t.tx("não responderam", "did not answer") }) };
                group_head(ui, if speeds.is_empty() { t.tx("Servidores conhecidos", "Known servers") } else { t.tx("Do mais rápido ao mais lento", "From the fastest to the slowest") }, &head, |_| {});
                for (n, i) in order.iter().enumerate() {
                    let (name, a, b, trusted) = &list[*i];
                    line(ui, name, 48.0, |ui| {
                        ui::at_right(ui, |ui| {
                            let edge = ui.max_rect().right();
                            if now.is_some_and(|s| s.fixed && s.servers.contains(a)) {
                                ui::badge(ui, t.tx("Em uso", "In use"), P.ok);
                            } else if ui.add_enabled_ui(!busy && now.is_some(), |ui| small(ui, t.tx("Usar", "Use"), name)).inner.clicked() {
                                let to = Act::Dns(a.clone(), b.clone());
                                if *trusted { act = Some(to) } else { ask = Some(to) }
                            }
                            // the word and the button are not equally wide, and the times stand in a column
                            ui.add_space((62.0 - edge + ui.available_rect_before_wrap().right()).max(0.0));
                            if let Some(ms) = speed(*i) {
                                ui.add_space(8.0);
                                meter(ui, (ms / slowest) as f32, &format!("{} ms", t.num(ms, 0)), P.lime);
                                if n == 0 {
                                    ui::badge(ui, t.tx("Mais rápido", "Fastest"), P.ok);
                                }
                            }
                            if !trusted {
                                ui::badge(ui, t.t("optimizer.audit.dns.unverified"), P.warn);
                            }
                        });
                        letter(ui, name, 34.0);
                        ui.add_space(4.0);
                        ui::lines(ui, name, &format!("{a}  ·  {b}"));
                    });
                }
            });
        }
        ui.add_space(4.0);
        ui::fold(t.tx("Usar outros servidores", "Use other servers")).show(ui, |ui| ui.horizontal(|ui| {
            for (v, hint) in [(&mut self.tools.custom.0, t.tx("Principal", "Primary")), (&mut self.tools.custom.1, t.tx("Secundário", "Secondary"))] {
                let l = ui.label(hint);
                ui.add(egui::TextEdit::singleline(v).desired_width(130.0)).labelled_by(l.id);
            }
            let ok = dns::usable(&self.tools.custom.0) && dns::usable(&self.tools.custom.1);
            let tip = if ok { t.tx("Conecte o cabo ou o Wi-Fi para trocar o DNS", "Connect the cable or Wi-Fi to change DNS") } else { t.tx("Escreva dois endereços, como 1.1.1.1", "Write two addresses, like 1.1.1.1") };
            if ui::button(ui, t.tx("Usar estes", "Use these"), !busy && ok && now.is_some()).on_disabled_hover_text(tip).clicked() {
                ask = Some(Act::Dns(self.tools.custom.0.trim().into(), self.tools.custom.1.trim().into()));
            }
        }));
        if let Some(a) = ask {
            self.ask(Ask { question: t.tx("Você confia neste servidor?", "Do you trust this server?").into(), text: t.t("optimizer.audit.dns.unverifiedBody").into(), go: t.tx("Usar mesmo assim", "Use it anyway").into(), acts: vec![a] });
        } else if let Some(a) = act {
            self.push(&ctx, vec![a]);
        }
    }

    // ---- the card of each program

    fn gpus(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (t, ctx) = (cx.t, ui.ctx().clone());
        let (mut add, asking) = (false, self.tools.pick.running());
        let s = cx.sensors.snapshot();
        let one = if let [g] = s.gpus.as_slice() { Some(&g.name) } else { None };
        self.header(ui, t, t.tx("Placa de vídeo de cada programa", "Graphics card of each program"), t.tx("Vale quando o programa abrir de novo.", "It takes effect when the program opens again."), |ui| {
            // with one card there is nothing to win here
            let button = if one.is_some() { ui::act } else { ui::go };
            add = button(ui, "Plus", t.tx("Escolher um programa", "Choose a program"), !asking).clicked();
        });
        if add {
            self.tools.pick.open(&ctx, |d| d.add_filter("exe", &["exe"]).pick_file());
        }
        if let Some(g) = one {
            ui::notice(ui, P.muted, &format!("{} {g}. {}", t.tx("Este PC só tem uma placa, a", "This PC has only one card, the"), t.tx("Aqui a escolha não muda nada.", "The choice changes nothing here.")));
        }
        let mut act = self.tools.pick.poll().map(|p| Act::Gpu(p.display().to_string(), 2));
        self.tools.gpus.keep(&ctx, || Ok(apps::gpu_list().into_iter().map(|(p, n)| { let there = Path::new(&p).is_file(); (p, n, there) }).collect()));
        match self.tools.gpus.get().map(Vec::as_slice) {
            None => self.tools.gpus.wait(ui, t, "", 4, 52.0),
            Some([]) => ui::empty(ui, "MonitorCog", t.tx("O Windows escolhe por todos", "Windows chooses for all of them"), t.tx("Escolha um jogo ou programa para ele usar sempre a placa mais forte.", "Choose a game or program for it to always use the strongest card."), |_| {}),
            Some(l) => group(ui, P.line, |ui| for (exe, p, there) in l {
                let path = Path::new(exe);
                let name = path.file_stem().map_or(exe.clone(), |n| n.to_string_lossy().into_owned());
                line(ui, exe, 52.0, |ui| {
                    ui::at_right(ui, |ui| {
                        if self.busy(|a| matches!(a, Act::Gpu(x, _) | Act::GpuClear(x) if x.eq_ignore_ascii_case(exe))) {
                            ui::spinner(ui);
                            return;
                        }
                        if ui::icon_button(ui, "X", &format!("{} {name}", t.tx("Tirar da lista:", "Take off the list:"))).clicked() {
                            act = Some(Act::GpuClear(exe.clone()));
                        }
                        if !there {
                            ui::badge(ui, t.tx("O arquivo não existe mais", "The file is gone"), P.warn);
                            return;
                        }
                        for (n, text) in [(2, t.tx("Mais forte", "Strongest")), (1, t.tx("Econômica", "Power saving")), (0, t.tx("O Windows decide", "Windows decides"))] {
                            if ui::pick(ui, *p == n, text).clicked() && *p != n {
                                act = Some(Act::Gpu(exe.clone(), n));
                            }
                        }
                    });
                    face(ui, self.tools.icons.borrow_mut().get(exe, 0), &name, 34.0);
                    ui.add_space(4.0);
                    ui::lines(ui, &name, &path.parent().map_or(String::new(), |d| d.display().to_string()));
                });
            }),
        }
        if let Some(a) = act {
            self.push(&ctx, vec![a]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;

    /// Nothing without a name, an icon and a line of its own, and the names of the links of the old pages still open something.
    #[test]
    fn every_tool_is_complete() {
        let (pt, en) = (I18n::new(Lang::Pt), I18n::new(Lang::En));
        for k in Tool::ALL {
            assert!(ui::has_icon(k.icon()) && !k.words().is_empty() && !k.line(&pt).is_empty());
            assert!(k.name(&pt).chars().count() <= 24 && k.name(&en).chars().count() <= 24);
        }
        for id in ["priority", "uninstaller", "programs", "debloat", "apps", "windows", "defender", "dns"] {
            assert_eq!(Tool::ALL.iter().filter(|k| k.ids().contains(&id)).count(), 1, "{id}");
        }
        let c = catalog();
        for id in wintools::REPAIRS.iter().chain(&wintools::ADVANCED) {
            assert!(ui::has_icon(repair(id).0));
        }
        assert!(c.features.iter().all(|f| ui::has_icon(feature(&f.0).0)) && c.panels.iter().all(|p| ui::has_icon(panel(&p.0))));
    }

    /// Why a list could not be read and a way to try again, never a wait without an end: also when the thread that reads it died.
    #[test]
    fn a_list_that_was_not_read_can_be_read_again() {
        use egui_kittest::{Harness, kittest::Queryable};
        static TRIES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let (t, mut ready) = (I18n::new(Lang::Pt), false);
        let mut h = Harness::builder().with_size(vec2(600.0, 300.0)).build_ui_state(move |ui, l: &mut Lazy<&'static str>| {
            if !std::mem::replace(&mut ready, true) {
                egui_extras::install_image_loaders(ui.ctx());
                theme::install(ui.ctx());
            }
            l.keep(ui.ctx(), || match TRIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) {
                0 => Err("no network adapter in use".into()),
                1 => panic!("on purpose"),
                _ => Ok("here it is"),
            });
            match l.get() {
                Some(s) => _ = ui.label(*s),
                None => l.wait(ui, &t, "Falhou", 2, 40.0),
            }
        }, Lazy::default());
        for said in ["Falhou: nenhuma placa de rede em uso", "Falhou: o DarkHub falhou"] {
            until(&mut h, said);
            h.get_by_label("Tentar de novo").click();
            h.step();
        }
        until(&mut h, "here it is");
        fn until<T>(h: &mut Harness<T>, text: &str) {
            for _ in 0..400 {
                h.step();
                if h.query_by_label_contains(text).is_some() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("never seen: {text}");
        }
    }

    #[test]
    fn apps_have_a_name_in_each_language() {
        let (pt, en) = (I18n::new(Lang::Pt), I18n::new(Lang::En));
        assert_eq!((app_name("Dicas (Get Started)", &pt), app_name("Dicas (Get Started)", &en), app_name("Cortana", &en)), ("Dicas", "Get Started", "Cortana"));
        let accent = |s: &str| s.chars().any(|c| !c.is_ascii());
        for (id, name) in &catalog().bloatware {
            assert!(!accent(app_name(name, &en)) && !app_name(name, &pt).contains('('), "{id}: {name}");
        }
    }
}
