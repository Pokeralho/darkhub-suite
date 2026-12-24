//! Disk Studio & Rescue.
use crate::disk::{self, CARVE_TYPES, Copy, Repair};
use crate::engine_text::engine_text;
use crate::partition_page::Partitions;
use dh_core::Cx;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use eframe::egui::{self, Color32, RichText, Ui, vec2};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Default)]
enum Tab {
    #[default]
    Health,
    Partitions,
    Guard,
    Editor,
    Carve,
    Clone,
    Boot,
}

/// A repair on screen: what would be written, and the confirmation.
struct Review {
    title: String,
    repair: Repair,
    plan: Value,
    ack: bool,
    typed: String,
    job: Job<Value>,
    done: Option<Value>,
}

#[derive(Default)]
struct Guard {
    /// "plan" carries the repair it was asked for.
    job: Job<(String, Option<Repair>, Value)>,
    scanning: bool,
    error: String,
    saved: String,
    hits: Option<Vec<Value>>,
    /// The search was cancelled: `hits` is not all there is.
    partial: bool,
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Mode {
    #[default]
    Disk,
    Part,
    Image,
    Restore,
}

#[derive(Default)]
struct Cloner {
    mode: Mode,
    form: Copy,
    source: Option<Value>,
    target: Option<Value>,
    looked: (String, String),
    look: Job<(bool, String, Value)>,
    job: Job<Value>,
    checking: Job<(Copy, Value)>,
    checked: Option<(Copy, Value)>,
    typed: String,
    result: Option<Value>,
}

struct Carver {
    types: BTreeSet<&'static str>,
    out: Option<PathBuf>,
    found: Arc<Mutex<Vec<Value>>>,
    job: Job<Value>,
    result: Option<Value>,
    /// Disk being read or already read: the one on screen may be another.
    on: String,
}
impl Default for Carver {
    fn default() -> Self {
        Self { types: ["jpg", "png", "pdf", "docx", "xlsx", "mp4"].into(), out: None, found: Default::default(), job: Default::default(), result: None, on: String::new() }
    }
}

#[derive(Default)]
struct Editor {
    lba: String,
    sector: Option<Value>,
    job: Job<Value>,
    error: String,
    /// The sector as the user is writing it.
    edit: Option<String>,
}

#[derive(Default)]
pub struct Page {
    tab: Tab,
    drives: Option<Value>,
    drives_job: Job<Value>,
    target: String,
    info: Option<Value>,
    info_error: Option<Value>,
    info_job: Job<(String, Value)>,
    smart: Option<Result<Vec<Value>, String>>,
    smart_job: Job<Result<Vec<Value>, String>>,
    selected: Option<u64>,
    surface: Option<Value>,
    surface_job: Job<Value>,
    surface_on: String,
    guard: Guard,
    review: Option<Review>,
    editor: Editor,
    carver: Carver,
    cloner: Cloner,
    parts: Partitions,
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn n(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0)
}
fn yes(v: &Value) -> bool {
    v.as_bool() == Some(true)
}
fn arr(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn size(t: &I18n, v: &Value) -> String {
    t.bytes(n(v) as f64)
}
fn whole(t: &I18n, v: u64) -> String {
    t.num(v as f64, 0)
}

/// Why the engine refused, in the user's language.
pub fn error_text(t: &I18n, v: &Value) -> String {
    match s(&v["code"]) {
        "access_denied" => t.t("rescue.needAdmin").into(),
        "disk_mismatch" => t.t("rescue.err.disk_mismatch").into(),
        "efi_disk" => t.t("rescue.err.efi_disk").into(),
        "efi_unknown" => t.t("rescue.err.efi_unknown").into(),
        "same_disk" => t.t("rescue.err.same_disk").into(),
        "same_disk_unknown" => t.t("rescue.err.same_disk_unknown").into(),
        "busy" => format!("{}.", t.t("rescue.job.running")),
        "confirm_required" => format!("{}.", t.t("rescue.guard.type")),
        "backup_failed" => t.t("rescue.part.err.backup_failed").into(),
        "bad_target" => t.tx("Escolha um disco da lista ou um arquivo de imagem.", "Pick a disk from the list or an image file.").into(),
        "disk_changed" => t.tx("Este número agora é de outro disco, ou o disco foi trocado. Nada foi gravado. Clique em Recarregar e escolha de novo.", "This number now belongs to another disk, or the disk was swapped. Nothing was written. Click Reload and choose again.").into(),
        "plan_changed" => t.tx("O disco mudou depois da revisão. Nada foi gravado. Revise de novo.", "The disk changed after the review. Nothing was written. Review it again.").into(),
        "device_gone" => t.tx("O disco foi desconectado ou parou de responder, e a operação parou.", "The disk was disconnected or stopped answering, and the operation stopped.").into(),
        "gpt_valid" => t.tx("Este disco tem uma tabela GPT íntegra. Um MBR novo esconderia as partições dela, então o DarkHub não o grava.", "This disk has an intact GPT. A new MBR would hide its partitions, so DarkHub does not write one.").into(),
        "mbr_in_use" => t.tx("Este disco usa MBR e tem partições. O GPT encontrado é resto de uma tabela antiga: não há o que reparar.", "This disk uses MBR and has partitions. The GPT found is left over from an old table: there is nothing to repair.").into(),
        "cancelled" => t.tx("A busca foi cancelada. Sem ela inteira não há o que gravar.", "The search was cancelled. Without all of it there is nothing to write.").into(),
        "system_unknown" => t.tx("Não foi possível saber qual é o disco do Windows, então nada é gravado.", "It was not possible to tell which disk holds Windows, so nothing is written.").into(),
        _ => match s(&v["error"]) {
            "" => t.tx("O motor de disco parou sem responder.", "The disk engine stopped without an answer.").into(),
            e => engine_text(t, e),
        },
    }
}

fn drive_name(t: &I18n, d: &Value) -> String {
    // the engine leaves quotes around some models; mount points tell equal drives apart
    let model = s(&d["model"]).trim_matches('"').trim();
    let mounts: Vec<&str> = arr(&d["volumes"]).iter().flat_map(|v| arr(&v["mount_points"])).map(s).filter(|m| m.len() == 3).map(|m| &m[..2]).collect();
    let mut o = format!("{} {} · {} · {}", t.t("rescue.disk"), n(&d["index"]), if model.is_empty() { s(&d["bus"]) } else { model }, size(t, &d["size"]));
    if !mounts.is_empty() {
        o += &format!(" · {}", mounts.join(" "));
    }
    if yes(&d["is_system"]) {
        o += &format!(" · {}", t.t("rescue.systemTag"));
    }
    o
}
/// `engine_text` for the notes and names of a plan.
fn say(t: &I18n, text: &str) -> String {
    match text {
        "Há setores ilegíveis onde ficam a tabela ou o começo das partições" => t.tx("Há setores ilegíveis onde ficam a tabela ou o começo das partições", "There are unreadable sectors where the table or the start of the partitions is").into(),
        "O resto do GPT antigo no fim do destino foi apagado." => t.tx("O resto do GPT antigo no fim do destino foi apagado.", "What was left of the old GPT at the end of the target was erased.").into(),
        _ => engine_text(t, text),
    }
}
fn part_name(t: &I18n, p: &Value) -> String {
    format!("#{} · {} {} · {}", n(&p["index"]), s(&p["fs"]), s(&p["label"]), size(t, &p["size"]))
}
fn drive_target(d: &Value) -> String {
    format!("disk:{}", n(&d["index"]))
}

pub struct Segment {
    pub id: Option<u64>,
    pub name: String,
    pub size: u64,
    pub color: Color32,
}
/// One button per partition or gap, as wide as its share of the disk but never too small to click.
pub fn map_bar(ui: &mut Ui, t: &I18n, segments: &[Segment], selected: Option<u64>) -> Option<u64> {
    if segments.is_empty() {
        ui::help(ui, t.t("rescue.map.empty"));
        return None;
    }
    let total: f64 = segments.iter().map(|s| s.size as f64).sum::<f64>().max(1.0);
    let share: Vec<f32> = segments.iter().map(|s| ((s.size as f64 / total) as f32).max(0.03)).collect();
    let sum: f32 = share.iter().sum();
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), egui::Sense::hover());
    let mut x = r.left();
    let mut clicked = None;
    for (g, w) in segments.iter().zip(share) {
        let w = r.width() * w / sum;
        let rect = egui::Rect::from_min_size(egui::pos2(x, r.top()), vec2(w - 2.0, r.height()));
        x += w;
        let on = g.id.is_some() && g.id == selected;
        let size = t.bytes(g.size as f64);
        let text = RichText::new(if w > 150.0 { format!("{}   {size}", g.name) } else { g.name.clone() }).size(11.5).color(P.strong);
        let b = egui::Button::new(text).truncate().fill(g.color).stroke(egui::Stroke::new(if on { 2.0 } else { 1.0 }, if on { P.corona } else { P.line }));
        let b = ui.put(rect, b).on_hover_text(format!("{} · {}", g.name, t.bytes(g.size as f64)));
        if b.clicked() && g.id.is_some() {
            clicked = g.id;
        }
    }
    clicked
}
/// Colour by family of file system: data, not state.
pub fn fs_color(fs: &str) -> Color32 {
    let f = fs.to_uppercase();
    if f == "NTFS" || f == "REFS" {
        Color32::from_rgb(0x2a, 0x4a, 0x78)
    } else if f.contains("FAT") {
        Color32::from_rgb(0x2b, 0x5e, 0x4c)
    } else if f.starts_with("EXT") || f == "LINUX" {
        Color32::from_rgb(0x74, 0x4a, 0x26)
    } else {
        P.raised
    }
}

fn progress(ui: &mut Ui, t: &I18n, kind: &str, label: &str) {
    let ev = disk::progress().filter(|p| p.0 == kind).map(|p| p.1).unwrap_or_default();
    ui.horizontal(|ui| {
        ui.label(label);
        if ev["percent"].is_number() {
            let eta = n(&ev["eta_s"]);
            let left = if eta >= 3600 { format!("{} h {:02} min", eta / 3600, eta / 60 % 60) } else { format!("{} min {:02} s", eta / 60, eta % 60) };
            ui.label(RichText::new(format!("{}%  ·  {} / {}  ·  {}/s  ·  {left}", t.num(ev["percent"].as_f64().unwrap_or(0.0), 1), size(t, &ev["bytes"]), size(t, &ev["total"]), size(t, &ev["speed_bps"]))).font(theme::mono(12.0)).color(P.soft));
        }
    });
    let w = ui.available_width();
    ui::bar(ui, ev["percent"].as_f64().unwrap_or(0.0) as f32 / 100.0, P.corona, w);
    if ui::button(ui, t.t("rescue.cancel"), true).clicked() {
        disk::cancel();
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
}

/// `tested`: part of the map already read; the rest is grey.
fn blocks(ui: &mut Ui, t: &I18n, map: &str, tested: f64) {
    let cols = 60;
    let w = ui.available_width() / cols as f32;
    let rows = map.len().div_ceil(cols);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), rows as f32 * 11.0), egui::Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, t.t("rescue.surface.map")));
    for (i, c) in map.bytes().enumerate() {
        let min = r.min + vec2((i % cols) as f32 * w, (i / cols) as f32 * 11.0);
        let color = match c {
            _ if i as f64 >= tested * map.len() as f64 => P.line,
            b'3' => P.bad,
            b'2' => P.warn,
            b'1' => P.warn.gamma_multiply(0.5),
            _ => P.ok.gamma_multiply(0.45),
        };
        ui.painter().rect_filled(egui::Rect::from_min_size(min, vec2(w - 1.0, 10.0)), 1.0, color);
    }
}

impl dh_core::Page for Page {
    fn open_tab(&mut self, t: &str) {
        self.tab = match t {
            "partitions" => Tab::Partitions,
            "guard" => Tab::Guard,
            "editor" => Tab::Editor,
            "carve" => Tab::Carve,
            "clone" => Tab::Clone,
            "boot" => Tab::Boot,
            _ => Tab::Health,
        };
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let ctx = ui.ctx().clone();
        self.collect(&ctx);
        ui::title(ui, t.t("rescue.title"), t.t("rescue.subtitle"));
        // another disk would throw the edit away
        let editing = self.editor.edit.is_some();
        ui.add_enabled_ui(!editing, |ui| ui.horizontal_wrapped(|ui| {
            let drives = self.drives.clone().unwrap_or_default();
            let list = arr(&drives["drives"]);
            let current = list.iter().find(|d| drive_target(d) == self.target).map_or_else(|| if self.target.is_empty() { t.t("rescue.loading").to_string() } else { self.target.clone() }, |d| drive_name(t, d));
            let mut pick = None;
            let r = dh_core::ui::combo("disk").width(420.0).selected_text(current).show_ui(ui, |ui| {
                for d in list {
                    if dh_core::ui::pick(ui, drive_target(d) == self.target, drive_name(t, d)).clicked() {
                        pick = Some(drive_target(d));
                    }
                }
            }).response;
            crate::name(&r, egui::Role::ComboBox, t.tx("Disco", "Disk"));
            if ui::button(ui, t.t("rescue.openImage"), true).clicked() {
                pick = pick.or(rfd::FileDialog::new().add_filter("img, raw, dd, bin, iso", &["img", "raw", "dd", "bin", "iso"]).add_filter("*", &["*"]).pick_file().map(|p| p.display().to_string()));
            }
            if ui::button(ui, t.t("rescue.reload"), !self.info_job.running()).clicked() {
                self.reload(&ctx);
            }
            if let Some(p) = pick.filter(|p| *p != self.target) {
                self.choose(&ctx, p);
            }
        }));
        if editing {
            ui::help(ui, t.tx("Para trocar de disco, grave ou descarte antes a edição do setor.", "To change disk, write or discard the sector edit first."));
        }
        if self.system_disk() {
            ui.label(RichText::new(t.t("rescue.systemDisk")).color(P.warn));
        }
        if let Some(d) = self.drives.as_ref().filter(|d| !yes(&d["ok"])) {
            ui::notice(ui, P.bad, &error_text(t, d));
        }
        if self.info_error.as_ref().is_some_and(|e| s(&e["code"]) == "access_denied") {
            ui::admin_gate(ui, t, "disk-rescue");
        } else if let Some(e) = &self.info_error {
            ui::notice(ui, P.bad, &error_text(t, e));
        }
        let labels = [
            (Tab::Health, t.t("rescue.tab.health")),
            (Tab::Partitions, t.t("rescue.tab.partitions")),
            (Tab::Carve, t.tx("Recuperar arquivos", "Recover files")),
            (Tab::Clone, t.t("rescue.tab.clone")),
            (Tab::Guard, t.tx("Reparar tabela", "Repair the table")),
            (Tab::Editor, t.tx("Editor de setores", "Sector editor")),
            (Tab::Boot, t.t("rescue.tab.boot")),
        ];
        ui::tabs(ui, &mut self.tab, &labels);
        if self.target.is_empty() {
            ui::help(ui, t.t("rescue.noTarget"));
            return;
        }
        match self.tab {
            Tab::Health => self.health(ui, t),
            Tab::Partitions => {
                self.parts.show(ui, t, disk::disk_number(&self.target));
                if std::mem::take(&mut self.parts.changed) {
                    self.reload(&ctx);
                }
            }
            Tab::Guard => self.guard(ui, t),
            Tab::Editor => self.editor(ui, t),
            Tab::Carve => self.carve(ui, t),
            Tab::Clone => self.clone_tab(ui, t),
            Tab::Boot => self.boot(ui, t),
        }
        self.show_review(&ctx, t);
    }
}

impl Page {
    fn system_disk(&self) -> bool {
        self.drives.as_ref().is_some_and(|d| arr(&d["drives"]).iter().any(|d| drive_target(d) == self.target && yes(&d["is_system"])))
    }

    /// Identity of the chosen disk, as the list on screen has it.
    fn id(&self) -> String {
        self.drives.as_ref().map(|d| disk::identity(d, &self.target)).unwrap_or_default()
    }
    /// A command about the chosen disk.
    fn args(&self, cmd: &str, more: &[&str]) -> Vec<String> {
        [&[cmd, &self.target, &disk::id_arg(&self.id())], more].concat().into_iter().map(String::from).collect()
    }
    fn name_of(&self, t: &I18n, target: &str) -> String {
        self.drives.iter().flat_map(|d| arr(&d["drives"])).find(|d| drive_target(d) == target).map_or(target.into(), |d| drive_name(t, d))
    }
    /// Before the first answer there is nothing to show; without administrator nothing can be read.
    fn readable(&self) -> bool {
        !self.info_job.running() && self.info_error.as_ref().is_none_or(|e| s(&e["code"]) != "access_denied")
    }

    fn reload(&mut self, ctx: &egui::Context) {
        self.drives_job.start(ctx, || disk::engine(&["list-drives"]));
        self.smart = None;
        self.parts.forget();
        self.inspect(ctx);
    }

    fn choose(&mut self, ctx: &egui::Context, target: String) {
        // a search on the disk left behind has no screen any more, and would hold every other one
        if self.guard.job.running() && matches!(disk::busy_with(), Some("scan" | "repair")) {
            disk::cancel();
        }
        self.target = target;
        self.info = None;
        self.info_error = None;
        self.selected = None;
        self.review = None;
        self.guard = Guard::default();
        self.editor = Editor::default();
        self.inspect(ctx);
    }

    fn inspect(&mut self, ctx: &egui::Context) {
        let target = self.target.clone();
        if !target.is_empty() {
            let a = self.args("inspect", &[]);
            self.info_job.start(ctx, move || {
                let v = disk::engine(&a);
                (target, v)
            });
        }
    }

    /// Answers of the threads.
    fn collect(&mut self, ctx: &egui::Context) {
        if self.drives.is_none() && !self.drives_job.running() {
            self.drives_job.start(ctx, || disk::engine(&["list-drives"]));
        }
        if let Some(r) = self.drives_job.poll() {
            let v = r.unwrap_or_default();
            let old = self.drives.replace(v.clone());
            // the number went to another disk: nothing on screen is about it
            let swapped = |t: &str| old.as_ref().is_some_and(|o| yes(&o["ok"]) && yes(&v["ok"]) && disk::identity(o, t) != disk::identity(&v, t));
            if swapped(&self.cloner.form.source) || swapped(&self.cloner.form.target) {
                self.cloner.form = Copy { to_image: self.cloner.form.to_image, verify: self.cloner.form.verify, ..Default::default() };
                (self.cloner.source, self.cloner.target, self.cloner.checked) = (None, None, None);
            }
            for on in [&mut self.surface_on, &mut self.carver.on] {
                if swapped(on) {
                    on.clear();
                }
            }
            if swapped(&self.target) {
                self.parts = Partitions::default();
                let now = if disk::identity(&v, &self.target).is_empty() { String::new() } else { self.target.clone() };
                self.choose(ctx, now);
            }
            if self.target.is_empty() {
                if let Some(d) = arr(&v["drives"]).first() {
                    self.choose(ctx, drive_target(d));
                }
            }
        }
        if let Some(r) = self.info_job.poll() {
            let (target, v) = r.unwrap_or_else(|_| (self.target.clone(), Value::Null));
            if target == self.target {
                (self.info, self.info_error) = if yes(&v["ok"]) { (Some(v), None) } else { (None, Some(v)) };
            }
        }
        if let Some(r) = self.smart_job.poll() {
            self.smart = Some(r.unwrap_or_else(|_| Err(String::new())));
        }
        if let Some(r) = self.surface_job.poll() {
            self.surface = Some(r.unwrap_or_default());
        }
        if let Some(r) = self.guard.job.poll() {
            self.guard.scanning = false;
            let (title, repair, v) = r.unwrap_or_default();
            if v["volumes"].is_array() {
                self.guard.hits = Some(arr(&v["volumes"]).to_vec());
                self.guard.partial = yes(&v["cancelled"]);
            }
            if !yes(&v["ok"]) {
                self.guard.error = v.to_string();
            } else if let Some(repair) = repair {
                self.review = Some(Review { title, repair, plan: v["plan"].clone(), ack: false, typed: String::new(), job: Job::default(), done: None });
            } else if let Some(o) = v["out"].as_str() {
                self.guard.saved = o.into();
            }
        }
        if let Some(r) = self.editor.job.poll() {
            let v = r.unwrap_or_default();
            if yes(&v["ok"]) {
                self.editor.lba = n(&v["lba"]).to_string();
                self.editor.error.clear();
                self.editor.sector = Some(v);
            } else {
                self.editor.error = v.to_string();
            }
        }
        if let Some(r) = self.carver.job.poll() {
            self.carver.result = Some(r.unwrap_or_default());
        }
    }

    // ---------------------------------------------------------------- health

    fn health(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        ui::card(ui, |ui| {
            ui::section(ui, t.t("rescue.health.map"));
            let Some(i) = &self.info else {
                if self.info_job.running() {
                    dh_core::ui::spinner(ui);
                } else {
                    ui::help(ui, &self.info_error.as_ref().map_or("--".into(), |e| error_text(t, e)));
                }
                return;
            };
            let segments: Vec<Segment> = arr(&i["layout"]).iter().map(|p| {
                let free = s(&p["kind"]) == "unallocated";
                let label = s(&p["label"]);
                Segment { id: p["index"].as_u64(), name: if free { t.t("rescue.map.free").into() } else if label.is_empty() { s(&p["fs"]).into() } else { format!("{} \"{label}\"", s(&p["fs"])) }, size: n(&p["size"]), color: if free { P.panel } else { fs_color(s(&p["fs"])) } }
            }).collect();
            if let Some(id) = map_bar(ui, t, &segments, self.selected) {
                self.selected = if self.selected == Some(id) { None } else { Some(id) };
            }
            let id = if s(&i["scheme"]) == "gpt" { format!("GUID {}", i["gpt"]["primary"]["disk_guid"].as_str().or(i["gpt"]["backup"]["disk_guid"].as_str()).unwrap_or("--")) } else { format!("{} {}", t.t("rescue.health.sig"), s(&i["mbr"]["disk_signature"])) };
            ui.label(RichText::new(format!("{}  ·  {}  ·  {} {} x {} B  ·  {id}", s(&i["scheme"]).to_uppercase(), size(t, &i["size"]), whole(t, n(&i["total_sectors"])), t.t("rescue.sectors"), n(&i["sector_size"]))).font(theme::mono(11.5)).color(P.muted));
            if arr(&i["problems"]).is_empty() {
                ui.label(RichText::new(t.t("rescue.health.tableOk")).color(P.ok));
            }
            for p in arr(&i["problems"]) {
                ui.label(RichText::new(say(t, s(p))).color(P.warn));
            }
            egui::Grid::new("layout").num_columns(5).spacing([22.0, 6.0]).striped(true).show(ui, |ui| {
                for h in ["#", t.t("rescue.fs"), t.t("rescue.type"), t.t("rescue.start"), t.t("rescue.size")] {
                    ui.label(RichText::new(h).size(11.5).color(P.muted));
                }
                ui.end_row();
                for p in arr(&i["layout"]).iter().filter(|p| s(&p["kind"]) != "unallocated") {
                    let id = p["index"].as_u64();
                    if dh_core::ui::pick(ui, id == self.selected, id.map_or("-".into(), |i| i.to_string())).clicked() {
                        self.selected = if self.selected == id { None } else { id };
                    }
                    ui.label(format!("{} {}", s(&p["fs"]), s(&p["label"])));
                    ui.label(RichText::new(format!("{}{}", s(&p["type_name"]), if yes(&p["boot"]) { format!(" ({})", t.t("rescue.active")) } else { String::new() })).color(P.soft));
                    ui.label(RichText::new(whole(t, n(&p["start_lba"]))).font(theme::mono(12.0)));
                    ui.label(RichText::new(size(t, &p["size"])).font(theme::mono(12.0)));
                    ui.end_row();
                }
            });
        });
        let number = disk::disk_number(&self.target);
        if self.smart.is_none() && !self.smart_job.running() && number.is_some() {
            self.smart_job.start(&ctx, disk::smart);
        }
        ui::card(ui, |ui| {
            ui::section(ui, t.t("rescue.smart.title"));
            let Some(number) = number else {
                ui::help(ui, t.t("rescue.smart.image"));
                return;
            };
            match &self.smart {
                None => {
                    dh_core::ui::spinner(ui);
                }
                Some(Err(e)) => ui::notice(ui, P.bad, e),
                Some(Ok(l)) => match l.iter().find(|d| n(&d["number"]) == u64::from(number) && d["number"].is_number()) {
                    None => {
                        ui::help(ui, t.t("rescue.smart.none"));
                    }
                    Some(d) => smart_facts(ui, t, d),
                },
            }
        });
        ui::card(ui, |ui| {
            ui::section(ui, t.t("rescue.surface.title"));
            let what = self.selected.map_or(t.t("rescue.surface.whole").to_string(), |i| format!("{} #{i}", t.t("rescue.surface.part")));
            ui::help(ui, &format!("{what} · {}", t.t("rescue.surface.help")));
            if self.surface_job.running() {
                let label = if self.surface_on == self.target { t.t("rescue.surface.running").to_string() } else { format!("{} · {}", t.t("rescue.surface.running"), self.name_of(t, &self.surface_on)) };
                progress(ui, t, "surface", &label);
            } else if ui::button(ui, t.t("rescue.surface.run"), self.readable() && disk::busy_with().is_none()).clicked() {
                let mut a = self.args("surface-test", &[]);
                self.surface_on = self.target.clone();
                if let Some(i) = self.selected {
                    a.extend(["--part".into(), i.to_string()]);
                }
                self.surface = None;
                self.surface_job.start(&ctx, move || disk::stream("surface", &a, |_| {}));
            }
            if self.surface_on != self.target {
                return; // the result is of another disk
            }
            let live = disk::progress().filter(|p| p.0 == "surface").map(|p| p.1).filter(|v| v["map"].is_string());
            let shown = live.as_ref().map(|v| (v, "map_bytes", "total")).or(self.surface.as_ref().map(|v| (v, "bytes_tested", "bytes_total")));
            if let Some((v, done, total)) = shown && let Some(m) = v["map"].as_str() {
                blocks(ui, t, m, n(&v[done]) as f64 / n(&v[total]).max(1) as f64);
            }
            match &self.surface {
                Some(v) if yes(&v["ok"]) => {
                    let bad = n(&v["bad"]);
                    ui.label(RichText::new(format!("{} {} · {bad} {} · {} {} · {} {} ms{}", whole(t, n(&v["blocks"])), t.t("rescue.surface.blocks"), t.t("rescue.surface.bad"), n(&v["slow"]) + n(&v["very_slow"]), t.t("rescue.surface.slow"), t.t("rescue.surface.max"), t.num(v["max_latency_ms"].as_f64().unwrap_or(0.0), 1), if yes(&v["complete"]) { String::new() } else { format!(" · {}", t.t("rescue.surface.partial")) })).color(if bad > 0 { P.bad } else { P.text }));
                }
                Some(v) => ui::notice(ui, P.bad, &error_text(t, v)),
                None => {}
            }
        });
    }

    // ---------------------------------------------------------------- repairs

    fn plan(&mut self, ctx: &egui::Context, title: String, repair: Repair) {
        self.guard.error.clear();
        self.guard.saved.clear();
        self.guard.job.start(ctx, move || {
            let v = repair.preview();
            (title, Some(repair), v)
        });
    }

    fn guard(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        let idle = !self.guard.job.running() && disk::busy_with().is_none() && self.info.is_some();
        let (target, id) = (self.target.clone(), self.id());
        ui::card(ui, |ui| {
            ui::section(ui, t.t("rescue.guard.title"));
            ui::help(ui, t.t("rescue.guard.help"));
            if let Some(i) = &self.info {
                let state = |c: &Value| if !yes(&c["present"]) { (t.t("rescue.guard.absent"), P.muted) } else if yes(&c["valid"]) { (t.t("rescue.guard.valid"), P.ok) } else { (t.t("rescue.guard.corrupt"), P.bad) };
                let mbr = if yes(&i["mbr"]["signature_ok"]) { (t.t("rescue.guard.valid"), P.ok) } else { (t.t("rescue.guard.corrupt"), P.bad) };
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 36.0;
                    for (k, (v, c)) in [("MBR (LBA 0)", mbr), (t.t("rescue.guard.gptPrimary"), state(&i["gpt"]["primary"])), (t.t("rescue.guard.gptBackup"), state(&i["gpt"]["backup"]))] {
                        ui::stat(ui, k, v, c);
                    }
                });
            }
            if self.system_disk() {
                ui.label(RichText::new(t.t("rescue.guard.readOnly")).color(P.warn));
            }
            ui.horizontal_wrapped(|ui| {
                if ui::primary(ui, t.t("rescue.guard.planGpt"), idle).clicked() {
                    let mode = self.info.as_ref().map_or("auto", disk::gpt_mode);
                    self.plan(&ctx, t.t("rescue.guard.gptTitle").into(), Repair::new(&target, &id, "gpt", &["restore-gpt", "--mode", mode]));
                }
                if ui::button(ui, t.t("rescue.guard.scan"), idle).clicked() {
                    self.guard = Guard { scanning: true, ..Guard::default() };
                    let a = self.args("scan-vbr", &[]);
                    self.guard.job.start(&ctx, move || (String::new(), None, disk::stream("scan", &a, |_| {})));
                }
                if ui::button(ui, t.t("rescue.guard.backup"), idle).clicked() {
                    self.guard.saved.clear();
                    self.guard.error.clear();
                    let (target, id) = (target.clone(), id.clone());
                    self.guard.job.start(&ctx, move || (String::new(), None, match disk::backup_path(&target, "tabela") {
                        Ok(out) => disk::engine(&["backup-table", &target, "--out", &out, &disk::id_arg(&id)]),
                        Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }),
                    }));
                }
                if ui::button(ui, t.t("rescue.guard.restore"), idle).clicked() {
                    if let Some(f) = rfd::FileDialog::new().set_directory(disk::backup_dir(&self.target)).add_filter("dhbk", &["dhbk"]).pick_file() {
                        self.plan(&ctx, t.t("rescue.guard.restoreTitle").into(), Repair::new(&target, &id, "antes-de-restaurar", &["restore-backup", "--from", &f.display().to_string()]));
                    }
                }
            });
            if self.guard.scanning && self.guard.job.running() {
                progress(ui, t, disk::busy_with().unwrap_or("scan"), t.t("rescue.guard.scanning"));
            }
            self.guard_answer(ui, t);
        });
        if let Some(h) = self.guard.hits.clone() {
            ui::card(ui, |ui| {
                ui::section(ui, &format!("{} ({})", t.t("rescue.guard.found"), h.len()));
                if self.guard.partial {
                    ui.label(RichText::new(t.tx("A busca foi cancelada antes do fim: pode haver outros volumes. Procure de novo até o fim para reconstruir a tabela.", "The search was cancelled before the end: there may be other volumes. Search again to the end to rebuild the table.")).color(P.warn));
                } else if h.is_empty() {
                    ui::help(ui, t.t("rescue.guard.noneFound"));
                }
                for v in &h {
                    ui.label(RichText::new(format!("{} {}   LBA {}   {}", s(&v["fs"]), s(&v["label"]), whole(t, n(&v["start_lba"])), size(t, &v["size"]))).font(theme::mono(12.0)));
                }
                if !h.is_empty() && ui::button(ui, t.t("rescue.guard.planMbr"), idle && !self.guard.partial).clicked() {
                    self.plan(&ctx, t.t("rescue.guard.mbrTitle").into(), Repair::new(&target, &id, "mbr", &["rebuild-mbr", "--volumes", &Value::from(h.clone()).to_string()]));
                }
            });
        }
    }

    fn guard_answer(&self, ui: &mut Ui, t: &I18n) {
        if !self.guard.error.is_empty() {
            ui::notice(ui, P.bad, &error_text(t, &serde_json::from_str(&self.guard.error).unwrap_or_default()));
        }
        if !self.guard.saved.is_empty() {
            ui::notice(ui, P.ok, &format!("{} {}", t.t("rescue.guard.backupSaved"), self.guard.saved));
        }
    }

    fn boot(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        let locked = self.system_disk();
        ui::card(ui, |ui| {
            ui::section(ui, t.t("rescue.boot.title"));
            let Some(i) = self.info.clone() else {
                let why = if self.info_job.running() { "rescue.loading" } else if self.target.starts_with("disk:") && !dh_core::sys::elevated() { "rescue.needAdmin" } else { return };
                ui::help(ui, t.t(why));
                return;
            };
            let scheme = s(&i["scheme"]);
            let entries = arr(&i["mbr"]["entries"]);
            let mut rows = vec![(t.t("rescue.boot.mode").to_string(), match scheme { "gpt" => "UEFI (GPT)", "mbr" => "BIOS / Legacy (MBR)", _ => "" }.to_string())];
            if scheme == "gpt" {
                let esp = arr(&i["layout"]).iter().find(|p| s(&p["type_name"]).starts_with("EFI System"));
                rows.push((t.t("rescue.boot.esp").into(), esp.map_or(t.t("rescue.boot.noEsp").into(), |e| format!("#{} · {} · {}", n(&e["index"]), size(t, &e["size"]), s(&e["fs"])))));
            }
            if scheme == "mbr" {
                rows.push((t.t("rescue.boot.code").into(), t.t(if yes(&i["mbr"]["boot_code_present"]) { "rescue.yes" } else { "rescue.no" }).into()));
                rows.push((t.t("rescue.boot.active").into(), entries.iter().find(|e| yes(&e["boot"])).map_or(t.t("rescue.boot.noActive").into(), |e| format!("#{}", n(&e["slot"])))));
            }
            ui::facts(ui, "boot", &rows);
            if scheme == "mbr" && !locked {
                ui.horizontal_wrapped(|ui| {
                    for e in entries.iter().filter(|e| s(&e["type"]) != "0xEE") {
                        let slot = n(&e["slot"]).to_string();
                        let title = format!("{} #{slot}", t.t("rescue.boot.setActive"));
                        if ui::button(ui, &title, !yes(&e["boot"]) && !self.guard.job.running()).clicked() {
                            let r = Repair::new(&self.target, &self.id(), "ativa", &["set-active", "--slot", &slot]);
                            self.plan(&ctx, title, r);
                        }
                    }
                });
            }
            self.guard_answer(ui, t);
        });
        ui::card(ui, |ui| {
            ui::section(ui, t.t("rescue.boot.offline"));
            ui::help(ui, t.t("rescue.boot.offlineHelp"));
            let mut text = "bcdboot W:\\Windows /s S: /f UEFI      (GPT)\nbcdboot W:\\Windows /s W: /f BIOS      (MBR)\nbootsect /nt60 W: /mbr               (MBR)";
            let r = ui.add(egui::TextEdit::multiline(&mut text).font(theme::mono(12.0)).desired_width(f32::INFINITY));
            crate::name(&r, egui::Role::MultilineTextInput, t.t("rescue.boot.offline"));
        });
    }

    fn show_review(&mut self, ctx: &egui::Context, t: &I18n) {
        let locked = self.system_disk();
        let Some(r) = &mut self.review else { return };
        if let Some(v) = r.job.poll() {
            r.done = Some(v.unwrap_or_default());
        }
        let busy = r.job.running();
        let mut close = false;
        let writes = arr(&r.plan["writes"]);
        let m = ui::modal(ctx, egui::Id::unique("review")).show(ctx, |ui| {
            ui.set_width(720.0);
            ui::section(ui, &r.title);
            let done = r.done.as_ref().is_some_and(|d| yes(&d["ok"]));
            if !done {
                ui::help(ui, t.t("rescue.guard.sub"));
            }
            egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                for x in arr(&r.plan["notes"]) {
                    ui.label(say(t, s(x)));
                }
                if writes.is_empty() {
                    ui.label(RichText::new(t.t("rescue.guard.nothing")).color(P.ok));
                }
                for (i, w) in writes.iter().enumerate() {
                    write_diff(ui, t, i, w);
                }
            });
            if !writes.is_empty() && locked {
                ui.label(RichText::new(t.t("rescue.guard.readOnly")).color(P.warn));
            }
            if !writes.is_empty() && !locked && !done {
                ui::notice(ui, P.warn, t.t("rescue.guard.warn"));
                ui.add_enabled(!busy, dh_core::ui::Check::new(&mut r.ack, t.t("rescue.guard.ack")));
                let number = disk::disk_number(&r.repair.target);
                if let Some(d) = number {
                    ui.horizontal(|ui| {
                        let l = ui.label(format!("{} ({d})", t.t("rescue.guard.type")));
                        ui.add_enabled(!busy, egui::TextEdit::singleline(&mut r.typed).desired_width(70.0)).labelled_by(l.id);
                    });
                }
                let ready = r.ack && number.is_none_or(|d| r.typed.trim() == d.to_string());
                if ui::danger(ui, t.t("rescue.guard.apply"), ready && !busy).clicked() {
                    let (repair, typed, plan) = (r.repair.clone(), r.typed.clone(), r.plan.clone());
                    r.job.start(ctx, move || repair.apply(&typed, &plan));
                }
            }
            if busy {
                dh_core::ui::spinner(ui);
            }
            match &r.done {
                Some(d) if yes(&d["ok"]) => ui::notice(ui, P.ok, &format!("{} {}", t.t("rescue.guard.done"), s(&d["result"]["backup_file"]))),
                Some(d) => {
                    let mut text = error_text(t, d);
                    if let Some(b) = d["backup_file"].as_str() {
                        text += &format!("\n{} {b}", t.tx("A gravação parou no meio. Os setores de antes estão salvos em", "Writing stopped halfway. The previous sectors are saved in"));
                    }
                    ui::notice(ui, P.bad, &text);
                }
                None => {}
            }
            close = ui::button(ui, t.t("rescue.close"), !busy).clicked();
        });
        if (close || m.should_close()) && !busy {
            let changed = r.done.is_some();
            if r.repair.args[0] == "write-sector" && r.done.as_ref().is_some_and(|d| yes(&d["ok"])) {
                self.editor.edit = None;
            }
            self.review = None;
            if changed {
                self.reload(ctx);
                // the sector on screen may be one of those just written
                if let Some(v) = &self.editor.sector {
                    self.read(ctx, n(&v["lba"]) as i64);
                }
            }
        }
    }

    // ---------------------------------------------------------------- sectors

    fn read(&mut self, ctx: &egui::Context, lba: i64) {
        let a = self.args("read-sector", &[&format!("--lba={lba}")]);
        self.editor.job.start(ctx, move || disk::engine(&a));
    }

    fn editor(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        if self.editor.sector.is_none() && self.editor.error.is_empty() && !self.editor.job.running() {
            self.read(&ctx, 0);
        }
        let mut go = None;
        let mut write = None;
        let locked = self.system_disk();
        let idle = !self.guard.job.running() && !self.editor.job.running() && disk::busy_with().is_none();
        ui::card(ui, |ui| {
            let (at, total) = self.editor.sector.as_ref().map_or((0, 0), |v| (n(&v["lba"]) as i64, n(&v["total_sectors"]) as i64));
            // moving on would throw the edit away
            ui.add_enabled_ui(self.editor.edit.is_none(), |ui| ui.horizontal_wrapped(|ui| {
                let l = ui.label("LBA");
                let r = ui.add(egui::TextEdit::singleline(&mut self.editor.lba).desired_width(130.0).font(theme::mono(12.5))).labelled_by(l.id);
                self.editor.lba.retain(|c| c.is_ascii_digit() || c == '-');
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui::button(ui, t.t("rescue.hex.go"), true).clicked() || enter {
                    go = self.editor.lba.parse().ok();
                }
                for (label, lba, on) in [("LBA 0", 0, true), ("LBA 1", 1, true), ("LBA -1", -1, true), (t.t("rescue.hex.prev"), at - 1, at > 0), (t.t("rescue.hex.next"), at + 1, at + 1 < total)] {
                    if ui::button(ui, label, on).clicked() {
                        go = Some(lba);
                    }
                }
            }));
            if !self.editor.error.is_empty() {
                ui::notice(ui, P.bad, &error_text(t, &serde_json::from_str(&self.editor.error).unwrap_or_default()));
            }
            let Some(v) = &self.editor.sector else { return };
            let d = &v["decoded"];
            let mut rows = vec![(t.t("rescue.hex.sig").to_string(), t.t(if yes(&d["signature_55aa"]) { "rescue.yes" } else { "rescue.no" }).to_string())];
            if d["vbr"].is_object() {
                rows.push((t.t("rescue.hex.vbr").into(), format!("{} {} · {} {}", s(&d["vbr"]["fs"]), s(&d["vbr"]["label"]), whole(t, n(&d["vbr"]["sectors"])), t.t("rescue.sectors"))));
            }
            let g = &d["gpt_header"];
            if g.is_object() {
                rows.push((t.t("rescue.hex.gpt").into(), t.t(if yes(&g["crc_ok"]) { "rescue.hex.crcOk" } else { "rescue.hex.crcBad" }).into()));
                rows.push((t.t("rescue.hex.entries").into(), format!("{} @ LBA {}", n(&g["num_entries"]), n(&g["entries_lba"]))));
                rows.push(("GUID".into(), s(&g["disk_guid"]).into()));
            }
            for e in arr(&d["mbr_entries"]) {
                rows.push((format!("{} #{}", t.t("rescue.hex.mbrTable"), n(&e["slot"])), format!("{} {} · LBA {} · {} {}", s(&e["type"]), s(&e["type_name"]), n(&e["lba_start"]), whole(t, n(&e["sectors"])), t.t("rescue.sectors"))));
            }
            if !yes(&d["signature_55aa"]) && !g.is_object() {
                ui::help(ui, t.t("rescue.hex.plain"));
            }
            ui::facts(ui, "decoded", &rows);
            ui.add_space(6.0);
            if locked {
                ui.label(RichText::new(t.t("rescue.guard.readOnly")).color(P.warn));
            }
            if let Some(edit) = &mut self.editor.edit {
                let before = s(&v["raw_hex"]);
                let bytes = before.len() / 2;
                ui::help(ui, &t.tx("Escreva os {n} bytes em hexadecimal; espaços e linhas não contam. Nada é gravado antes da revisão.", "Write the {n} bytes in hexadecimal; spaces and lines do not count. Nothing is written before the review.").replace("{n}", &bytes.to_string()));
                let now = hex_bytes(edit);
                ui.horizontal_top(|ui| {
                    let side = |ui: &mut Ui, text: String| {
                        ui.vertical(|ui| {
                            ui.add_space(4.0); // the margin inside the field
                            ui.add(egui::Label::new(RichText::new(text).font(theme::mono(12.0)).color(P.muted)).extend());
                        });
                    };
                    side(ui, (0..bytes.div_ceil(16)).map(|r| format!("{:04X}\n", r * 16)).collect());
                    let width = ui.fonts_mut(|f| f.glyph_width(&theme::mono(12.0), '0')) * 48.0 + 12.0;
                    let r = ui.add_enabled(idle, egui::TextEdit::multiline(edit).font(theme::mono(12.0)).desired_width(width).margin(egui::Margin::same(4)));
                    crate::name(&r, egui::Role::MultilineTextInput, t.tx("Bytes do setor em hexadecimal", "Bytes of the sector in hexadecimal"));
                    side(ui, now.as_deref().unwrap_or_default().chunks(16).map(|r| r.iter().map(|b| if (0x20..0x7f).contains(b) { *b as char } else { '.' }).chain(['\n']).collect::<String>()).collect());
                });
                let ready = match &now {
                    None => Err(t.tx("Há algo que não é hexadecimal, ou um byte pela metade.", "Something here is not hexadecimal, or a byte is cut in half.").to_string()),
                    Some(b) if b.len() != bytes => Err(t.tx("O setor tem {n} bytes; aqui há {m}.", "The sector has {n} bytes; there are {m} here.").replace("{n}", &bytes.to_string()).replace("{m}", &b.len().to_string())),
                    Some(b) => Ok(b.iter().zip(hex_bytes(before).unwrap_or_default()).filter(|(a, b)| **a != *b).count()),
                };
                match &ready {
                    Ok(c) => { ui::help(ui, &format!("{c} {}", t.t("rescue.guard.bytesChanged"))); }
                    Err(e) => { ui.label(RichText::new(e).color(P.warn)); }
                }
                let mut leave = false;
                ui.horizontal(|ui| {
                    if ui::primary(ui, t.tx("Revisar antes de gravar", "Review before writing"), idle && !locked && ready.is_ok_and(|c| c > 0)).clicked() {
                        write = now.map(|b| (at, b.iter().map(|b| format!("{b:02x}")).collect::<String>()));
                    }
                    leave = ui::button(ui, t.tx("Descartar a edição", "Discard the edit"), !self.guard.job.running()).clicked();
                });
                if leave {
                    self.editor.edit = None;
                }
                return;
            }
            if ui::button(ui, t.tx("Editar este setor", "Edit this sector"), idle && !locked).clicked() {
                self.guard.error.clear();
                self.editor.edit = Some(arr(&v["rows"]).iter().map(|r| s(&r["hex"]).split_whitespace().collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\n"));
            }
            let mut text: String = arr(&v["rows"]).iter().map(|r| format!("{:010X}  {}  {}\n", n(&r["offset"]), s(&r["hex"]), s(&r["ascii"]))).collect();
            // editable only in looks: the text is rebuilt every frame, so it can be selected and copied
            let r = ui.add(egui::TextEdit::multiline(&mut text).font(theme::mono(12.0)).desired_width(f32::INFINITY));
            crate::name(&r, egui::Role::MultilineTextInput, "Hex");
        });
        if let Some(lba) = go {
            self.read(&ctx, lba);
        }
        if let Some((lba, hex)) = write {
            let r = Repair::new(&self.target, &self.id(), "setor", &["write-sector", "--lba", &lba.to_string(), "--hex", &hex]);
            self.plan(&ctx, format!("{} · LBA {lba}", t.tx("Gravar o setor editado", "Write the edited sector")), r);
        }
        self.guard_answer(ui, t);
    }

    // ---------------------------------------------------------------- recovery

    fn carve(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        let running = self.carver.job.running();
        let mine = self.carver.on == self.target;
        ui::card(ui, |ui| {
            ui::section(ui, t.t("rescue.carve.title"));
            ui::help(ui, t.t("rescue.carve.help"));
            ui.label(t.t("rescue.carve.types"));
            ui.horizontal_wrapped(|ui| {
                for k in CARVE_TYPES {
                    let mut on = self.carver.types.contains(k);
                    if ui.add_enabled(!running, dh_core::ui::Check::new(&mut on, k.to_uppercase())).changed() {
                        if on { self.carver.types.insert(k); } else { self.carver.types.remove(k); }
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                if ui::button(ui, t.t("rescue.carve.pick"), !running).clicked() {
                    if let Some(d) = rfd::FileDialog::new().pick_folder() {
                        self.carver.out = Some(d);
                    }
                }
                ui.label(RichText::new(self.carver.out.as_ref().map_or(t.t("rescue.carve.noOut").into(), |p| p.display().to_string())).font(theme::mono(12.0)).color(P.soft));
            });
            ui::help(ui, t.t("rescue.carve.otherDisk"));
            let found = self.carver.found.lock().unwrap_or_else(|e| e.into_inner()).len();
            if running {
                let disk = if mine { String::new() } else { format!(" · {}", self.name_of(t, &self.carver.on)) };
                progress(ui, t, "carve", &format!("{}{disk} · {found} {}", t.t("rescue.carve.scanning"), t.t("rescue.carve.files")));
            } else if ui::primary(ui, t.t("rescue.carve.start"), self.carver.out.is_some() && !self.carver.types.is_empty() && self.readable() && disk::busy_with().is_none()).clicked() {
                let out = self.carver.out.clone().unwrap_or_default().display().to_string();
                let types: Vec<&str> = self.carver.types.iter().copied().collect();
                let a = self.args("carve", &["--out", &out, "--types", &types.join(",")]);
                self.carver.on = self.target.clone();
                self.carver.result = None;
                self.carver.found = Default::default();
                let list = self.carver.found.clone();
                self.carver.job.start(&ctx, move || disk::stream("carve", &a, move |v| {
                    let mut l = list.lock().unwrap_or_else(|e| e.into_inner());
                    // the files are all on disk; the list on screen stops here
                    if l.len() < 2000 {
                        l.push(v["file"].clone());
                    }
                }));
            }
            match self.carver.result.as_ref().filter(|_| mine) {
                Some(v) if yes(&v["ok"]) => {
                    ui.label(format!("{} {} {} · {}{}", t.t(if yes(&v["cancelled"]) { "rescue.carve.cancelled" } else { "rescue.carve.done" }), whole(t, n(&v["total_files"])), t.t("rescue.carve.files"), size(t, &v["total_bytes"]), if n(&v["bad_sectors"]) > 0 { format!(" · {} {}", n(&v["bad_sectors"]), t.t("rescue.badSectors")) } else { String::new() }));
                    if let Some(d) = &self.carver.out {
                        if ui::button(ui, t.tx("Abrir a pasta", "Open the folder"), true).clicked() {
                            dh_core::sys::open_path(d);
                        }
                    }
                }
                Some(v) => ui::notice(ui, P.bad, &error_text(t, v)),
                None => {}
            }
        });
        let list = self.carver.found.lock().unwrap_or_else(|e| e.into_inner());
        if mine && !list.is_empty() {
            ui::card(ui, |ui| {
                egui::ScrollArea::vertical().max_height(320.0).show_rows(ui, 18.0, list.len(), |ui, range| {
                    for f in &list[range] {
                        ui.horizontal(|ui| {
                            ui.add_sized(vec2(60.0, 18.0), egui::Label::new(RichText::new(s(&f["type"])).font(theme::mono(12.0))));
                            ui.add_sized(vec2(90.0, 18.0), egui::Label::new(RichText::new(size(t, &f["size"])).font(theme::mono(12.0))));
                            ui.add(egui::Label::new(RichText::new(s(&f["path"]).rsplit('\\').next().unwrap_or("")).font(theme::mono(12.0)).color(P.soft)).truncate());
                            if yes(&f["damaged"]) {
                                ui.label(RichText::new(t.tx("com setores ilegíveis", "with unreadable sectors")).color(P.warn));
                            }
                        });
                    }
                });
            });
        }
    }

    // ---------------------------------------------------------------- copies

    fn clone_tab(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        if let Some(r) = self.cloner.job.poll() {
            self.cloner.result = Some(r.unwrap_or_default());
            self.cloner.checked = None;
            self.cloner.target = None; // it has other partitions now
            self.reload(&ctx);
        }
        let c = &mut self.cloner;
        if let Some(r) = c.checking.poll() {
            c.checked = Some(r.unwrap_or_default());
            c.typed.clear();
        }
        if let Some(Ok((source, target, v))) = c.look.poll() {
            let slot = if source { &mut c.source } else { &mut c.target };
            if target == if source { c.form.source.clone() } else { c.form.target.clone() } {
                *slot = Some(v);
            }
        }
        let drives = self.drives.clone().unwrap_or_default();
        let list = arr(&drives["drives"]);
        let busy = c.job.running();
        let before = c.form.clone();
        ui::card(ui, |ui| {
            ui::section(ui, t.t("rescue.clone.title"));
            ui::help(ui, t.t("rescue.clone.help"));
            ui.add_enabled_ui(!busy, |ui| {
                let was = c.mode;
                ui::tabs(ui, &mut c.mode, &[(Mode::Disk, t.t("rescue.clone.mDisk")), (Mode::Part, t.t("rescue.clone.mPart")), (Mode::Image, t.t("rescue.clone.mImage")), (Mode::Restore, t.t("rescue.clone.mRestore"))]);
                if was != c.mode {
                    c.form = Copy { to_image: c.mode == Mode::Image, verify: true, ..Default::default() };
                    c.result = None;
                }
                let combo = |ui: &mut Ui, id: &str, value: &mut String, not: Option<&str>, writable: bool| {
                    let r = dh_core::ui::combo(id).width(440.0).selected_text(list.iter().find(|d| drive_target(d) == *value).map_or(t.t("rescue.clone.choose").into(), |d| drive_name(t, d))).show_ui(ui, |ui| {
                        for d in list.iter().filter(|d| !(writable && yes(&d["is_system"])) && Some(drive_target(d).as_str()) != not) {
                            dh_core::ui::choice(ui, value, drive_target(d), drive_name(t, d));
                        }
                    }).response;
                    crate::name(&r, egui::Role::ComboBox, t.tx("Disco", "Disk"));
                };
                let part = |ui: &mut Ui, id: &str, info: &Option<Value>, value: &mut Option<u64>, optional: bool| {
                    let name = |p: &Value| part_name(t, p);
                    let parts: Vec<&Value> = info.iter().flat_map(|i| arr(&i["layout"])).filter(|p| p["index"].is_number()).collect();
                    let empty = if info.is_none() { t.t("rescue.loading") } else if optional { t.t("rescue.surface.whole") } else { t.t("rescue.clone.choosePart") };
                    let r = dh_core::ui::combo(id).width(440.0).selected_text(parts.iter().find(|p| p["index"].as_u64() == *value).map_or(empty.into(), |p| name(p))).show_ui(ui, |ui| {
                        if optional {
                            dh_core::ui::choice(ui, value, None, empty);
                        }
                        for p in parts {
                            dh_core::ui::choice(ui, value, p["index"].as_u64(), name(p));
                        }
                    }).response;
                    crate::name(&r, egui::Role::ComboBox, t.tx("Partição", "Partition"));
                };
                ui.label(t.t(if c.mode == Mode::Restore { "rescue.clone.srcImage" } else { "rescue.clone.source" }));
                if c.mode == Mode::Restore {
                    ui.horizontal(|ui| {
                        if ui::button(ui, t.t("rescue.open"), true).clicked() {
                            if let Some(f) = rfd::FileDialog::new().add_filter("img, raw, dd, bin, iso", &["img", "raw", "dd", "bin", "iso"]).add_filter("*", &["*"]).pick_file() {
                                c.form.source = f.display().to_string();
                            }
                        }
                        ui.label(RichText::new(&c.form.source).font(theme::mono(12.0)));
                    });
                } else {
                    combo(ui, "source", &mut c.form.source, None, false);
                    if matches!(c.mode, Mode::Part | Mode::Image) && !c.form.source.is_empty() {
                        part(ui, "source part", &c.source, &mut c.form.source_part, c.mode == Mode::Image);
                    }
                }
                ui.label(t.t(if c.mode == Mode::Image { "rescue.clone.dstImage" } else { "rescue.clone.target" }));
                if c.mode == Mode::Image {
                    ui.horizontal(|ui| {
                        if ui::button(ui, t.t("rescue.saveAs"), true).clicked() {
                            if let Some(f) = rfd::FileDialog::new().set_file_name("disco.img").add_filter("img", &["img"]).save_file() {
                                c.form.target = f.display().to_string();
                            }
                        }
                        ui.label(RichText::new(&c.form.target).font(theme::mono(12.0)));
                    });
                } else {
                    let not = c.form.source.clone();
                    // the engine never writes to the disk it is reading, not even on another partition
                    combo(ui, "target", &mut c.form.target, Some(&not), true);
                    if matches!(c.mode, Mode::Part | Mode::Restore) && !c.form.target.is_empty() {
                        part(ui, "target part", &c.target, &mut c.form.target_part, c.mode == Mode::Restore);
                    }
                }
                dh_core::ui::check(ui, &mut c.form.verify, t.t("rescue.clone.verify"));
            });
            if c.form.target == c.form.source {
                c.form.target.clear();
            }
            if c.form.source != before.source {
                (c.form.source_part, c.source) = (None, None);
            }
            if c.form.target != before.target {
                (c.form.target_part, c.target) = (None, None);
            }
            if c.form != before {
                (c.checked, c.result) = (None, None);
            }
            // read the partitions of what was chosen, one at a time
            if !c.look.running() {
                let mut look = |source: bool, target: &str, seen: &mut String| {
                    if disk::disk_number(target).is_some() && seen != target {
                        *seen = target.into();
                        let (target, id) = (target.to_string(), disk::identity(&drives, target));
                        c.look.start(&ctx, move || {
                            let v = disk::engine(&["inspect", &target, &disk::id_arg(&id)]);
                            (source, target, v)
                        });
                        return true;
                    }
                    false
                };
                if c.source.is_none() {
                    c.looked.0.clear();
                }
                if c.target.is_none() {
                    c.looked.1.clear();
                }
                let _ = look(true, &c.form.source, &mut c.looked.0) || look(false, &c.form.target, &mut c.looked.1);
            }
            for v in [&c.source, &c.target].into_iter().flatten().filter(|v| !yes(&v["ok"])) {
                ui::notice(ui, P.bad, &error_text(t, v));
            }

            let ready = !c.form.source.is_empty() && !c.form.target.is_empty() && (c.mode != Mode::Part || (c.form.source_part.is_some() && c.form.target_part.is_some()));
            if !busy && ui::button(ui, t.t("rescue.clone.check"), ready && !c.checking.running() && disk::busy_with().is_none()).clicked() {
                let f = Copy { source_id: disk::identity(&drives, &c.form.source), target_id: disk::identity(&drives, &c.form.target), ..c.form.clone() };
                c.result = None;
                c.checking.start(&ctx, move || {
                    let v = f.check();
                    (f, v)
                });
            }
            if let Some((form, v)) = c.checked.clone().filter(|_| !busy) {
                if !yes(&v["ok"]) {
                    ui::notice(ui, P.bad, &error_text(t, &v));
                } else {
                    ui.label(format!("{} {}{}.", t.t("rescue.clone.willCopy"), size(t, &v["bytes"]), if v["target_bytes"].is_number() { format!(" {} {}", t.t("rescue.clone.into"), size(t, &v["target_bytes"])) } else { String::new() }));
                    if !form.to_image {
                        let disk = list.iter().find(|d| drive_target(d) == form.target).map(|d| drive_name(t, d)).unwrap_or_default();
                        let part = c.target.iter().flat_map(|i| arr(&i["layout"])).find(|p| form.target_part.is_some() && p["index"].as_u64() == form.target_part);
                        ui::notice(ui, P.warn, &match part {
                            Some(p) => format!("{}\n{disk}\n{}", t.tx("Tudo nesta partição será apagado e substituído. As outras partições do disco não mudam, mas são desmontadas durante a cópia.", "Everything on this partition will be erased and replaced. The other partitions of the disk do not change, but are dismounted during the copy."), part_name(t, p)),
                            None => format!("{}\n{disk}", t.t("rescue.clone.erase")),
                        });
                    }
                    let number = disk::disk_number(&form.target);
                    if let Some(d) = number {
                        ui.horizontal(|ui| {
                            let l = ui.label(format!("{} ({d})", t.t("rescue.guard.type")));
                            ui.add(egui::TextEdit::singleline(&mut c.typed).desired_width(70.0)).labelled_by(l.id);
                        });
                    }
                    let ok = number.is_none_or(|d| c.typed.trim() == d.to_string());
                    let go = if form.to_image { ui::primary(ui, t.t("rescue.clone.startImage"), ok) } else { ui::danger(ui, t.t("rescue.clone.start"), ok) };
                    if go.clicked() {
                        let typed = c.typed.clone();
                        c.job.start(&ctx, move || form.run(&typed, &v));
                    }
                }
            }
            if busy {
                let phase = disk::progress().map(|p| s(&p.1["phase"]).to_string()).unwrap_or_default();
                progress(ui, t, "clone", t.t(match phase.as_str() { "" => "rescue.clone.preparing", "verify" => "rescue.clone.verifying", _ => "rescue.clone.copying" }));
            }
            match &c.result {
                Some(v) if yes(&v["ok"]) => {
                    if yes(&v["cancelled"]) {
                        ui::notice(ui, P.warn, t.t("rescue.clone.cancelled"));
                    } else if v["verified"].as_bool() == Some(false) {
                        ui::notice(ui, P.bad, t.t("rescue.clone.verifyFailed"));
                    } else if n(&v["bad_sectors"]) > 0 {
                        ui::notice(ui, P.warn, t.tx("A cópia terminou, mas parte da origem não pôde ser lida. Esses trechos estão vazios no destino, e arquivos que passam por eles podem não abrir.", "The copy ended, but part of the source could not be read. Those parts are empty on the target, and files that go through them may not open."));
                    } else {
                        ui::notice(ui, P.ok, &format!("{} · {}{}", t.t("rescue.clone.done"), size(t, &v["bytes"]), if yes(&v["verified"]) { format!("\n{}", t.t("rescue.clone.verified")) } else { String::new() }));
                    }
                    if n(&v["bad_sectors"]) > 0 {
                        ui.label(RichText::new(format!("{} {} {}", n(&v["bad_sectors"]), t.t("rescue.badSectors"), t.t("rescue.clone.zeroed"))).color(P.warn));
                    }
                    for x in arr(&v["gpt_resized"]) {
                        ui.label(say(t, s(x)));
                    }
                    ui.label(RichText::new(format!("SHA-256 {}", s(&v["source_sha256"]))).font(theme::mono(11.0)).color(P.muted));
                }
                Some(v) => {
                    let mut text = error_text(t, v);
                    if matches!(s(&v["code"]), "device_gone" | "io_error") {
                        text += &format!("\n{}", t.tx("O destino pode ter ficado incompleto: não use essa cópia.", "The target may be incomplete: do not use this copy."));
                    }
                    ui::notice(ui, P.bad, &text);
                }
                None => {}
            }
        });
    }
}

/// Health counters of one drive (`disk::smart`). Used by the monitor too.
pub fn smart_facts(ui: &mut Ui, t: &I18n, d: &Value) {
    let num = |k: &str, unit: &str| d[k].as_f64().map_or(String::new(), |v| format!("{}{unit}", t.num(v, 0)));
    let health = match s(&d["health"]) {
        "Healthy" => t.tx("Saudável", "Healthy"),
        "Warning" => t.tx("Atenção", "Warning"),
        "Unhealthy" => t.tx("Com falha", "Failing"),
        h => h,
    };
    ui::facts(ui, &format!("smart{}", n(&d["number"])), &[
        (t.t("rescue.smart.health").into(), health.into()),
        // a drive with no sensor answers 0
        (t.t("rescue.smart.temp").into(), if n(&d["temperature"]) == 0 { String::new() } else { num("temperature", " °C") }),
        (t.t("rescue.smart.wear").into(), num("wear", "%")),
        (t.t("rescue.smart.hours").into(), num("powerOnHours", "")),
        (t.t("rescue.smart.readErr").into(), num("readErrorsUncorrected", "")),
        (t.t("rescue.smart.writeErr").into(), num("writeErrorsUncorrected", "")),
        ("Firmware".into(), s(&d["firmware"]).trim().into()),
    ]);
    if d["powerOnHours"].is_null() && !dh_core::sys::elevated() {
        ui::help(ui, t.tx("Os contadores (desgaste, horas, erros) só são lidos com o DarkHub aberto como administrador.", "The counters (wear, hours, errors) are only read with DarkHub open as administrator."));
    }
}

/// Bytes written as hexadecimal pairs, with any spacing between them.
fn hex_bytes(s: &str) -> Option<Vec<u8>> {
    let d: Vec<u32> = s.chars().filter(|c| !c.is_whitespace()).map(|c| c.to_digit(16)).collect::<Option<_>>()?;
    (d.len() % 2 == 0).then(|| d.chunks(2).map(|c| (c[0] * 16 + c[1]) as u8).collect())
}

/// Rows of 16 bytes that change, with one row of context.
fn changed_rows(before: &[u8], after: &[u8]) -> Vec<usize> {
    let total = before.len().max(after.len()).div_ceil(32);
    let row = |b: &[u8], r: usize| b.get(r * 32..((r + 1) * 32).min(b.len())).unwrap_or(&[]).to_vec();
    let diff: Vec<bool> = (0..total).map(|r| row(before, r) != row(after, r)).collect();
    (0..total).filter(|r| diff[r.saturating_sub(1)..(r + 2).min(total)].iter().any(|d| *d)).collect()
}

fn write_diff(ui: &mut Ui, t: &I18n, i: usize, w: &Value) {
    ui.add_space(6.0);
    ui.label(RichText::new(format!("LBA {} · {} · {} {} · {} {}", n(&w["lba"]), say(t, s(&w["what"])), n(&w["sectors"]), t.t("rescue.sectors"), n(&w["changed_bytes"]), t.t("rescue.guard.bytesChanged"))).font(theme::semibold(12.5)));
    let (a, b) = (s(&w["before_hex"]).as_bytes(), s(&w["after_hex"]).as_bytes());
    let rows = changed_rows(a, b);
    if rows.is_empty() {
        ui::help(ui, t.t("rescue.guard.sameFirst"));
        return;
    }
    let hex = |d: &[u8], r: usize| d.get(r * 32..((r + 1) * 32).min(d.len())).unwrap_or(&[]).chunks(2).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join(" ");
    dh_core::ui::fold(t.tx("Ver os bytes", "Show the bytes")).id_salt(("diff", i)).show(ui, |ui| {
        for (label, d, color) in [(t.tx("Atual", "Current"), a, P.bad), (t.tx("Depois", "After"), b, P.ok)] {
            ui::help(ui, label);
            for r in rows.iter().take(40) {
                ui.label(RichText::new(format!("{:04X}  {}", r * 16, hex(d, *r))).font(theme::mono(11.5)).color(if hex(a, *r) == hex(b, *r) { P.muted } else { color }));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Other tests share the one job slot: "busy" is answered with another click.
    fn write_from_screen(h: &mut egui_kittest::Harness<'static, Page>, t: &I18n) {
        use egui_kittest::kittest::Queryable;
        for _ in 0..600 {
            let r = h.state().review.as_ref().unwrap();
            let done = r.done.as_ref().filter(|_| !r.job.running());
            if let Some(d) = done.filter(|d| d["code"] != "busy") {
                assert!(yes(&d["ok"]), "{d}");
                h.step();
                h.get_by_label_contains(t.t("rescue.guard.done"));
                return;
            }
            if !r.job.running() {
                h.get_by_label(t.t("rescue.guard.apply")).click();
            }
            h.step();
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("never written");
    }

    /// The whole repair on an image file: preview, acknowledge, write, check the byte.
    #[test]
    fn repairs_an_image_from_the_screen() {
        use dh_core::{Page as _, i18n::Lang};
        use egui_kittest::{Harness, kittest::Queryable};
        let file = std::env::temp_dir().join(format!("dh-screen-{}.img", std::process::id()));
        let mut b = vec![0u8; 4 << 20];
        b[440..444].copy_from_slice(&[1, 2, 3, 4]);
        b[450] = 7; // one NTFS partition at LBA 2048 with 4096 sectors
        b[454..458].copy_from_slice(&2048u32.to_le_bytes());
        b[458..462].copy_from_slice(&4096u32.to_le_bytes());
        b[510..512].copy_from_slice(&[0x55, 0xaa]);
        std::fs::write(&file, &b).unwrap();
        let t = I18n::new(Lang::En);
        let mut page = Page { target: file.display().to_string(), drives: Some(serde_json::json!({ "ok": true, "drives": [] })), ..Default::default() };
        page.open_tab("boot");
        page.info = Some(disk::engine(&["inspect", &page.target]));
        let mut h = crate::testkit::screen(page, Lang::En);
        let wait = |h: &mut Harness<'static, Page>, what: &str| crate::testkit::wait(h, what);
        let set = format!("{} #1", t.t("rescue.boot.setActive"));
        wait(&mut h, &set);
        h.get_by_label(&set).click();
        wait(&mut h, t.t("rescue.guard.ack"));
        assert_eq!(std::fs::read(&file).unwrap(), b, "the preview writes nothing");
        h.get_by_label(t.t("rescue.guard.ack")).click();
        h.step();
        h.step();
        write_from_screen(&mut h, &t);
        let after = std::fs::read(&file).unwrap();
        assert_eq!(after[446], 0x80);
        // the engine writes the old CHS fields as "use the LBA"; type, place, size and everything else stay
        assert_eq!((&after[447..450], &after[451..454]), (&[254, 255, 255][..], &[254, 255, 255][..]));
        assert_eq!((after[450], &after[454..]), (b[450], &b[454..]));
        let backup = h.state().review.as_ref().unwrap().done.as_ref().unwrap()["result"]["backup_file"].as_str().unwrap().to_string();
        std::fs::remove_file(backup).unwrap();
        std::fs::remove_file(file).unwrap();
    }

    /// Edit, review, write and read again on an image file; the disk of Windows cannot even be edited.
    #[test]
    fn edits_a_sector_from_the_screen() {
        use dh_core::{Page as _, i18n::Lang};
        use egui_kittest::kittest::Queryable;
        let file = std::env::temp_dir().join(format!("dh-edit-{}.img", std::process::id()));
        let b = vec![0u8; 1 << 20];
        std::fs::write(&file, &b).unwrap();
        let t = I18n::new(Lang::En);
        let mut page = Page { target: file.display().to_string(), drives: Some(serde_json::json!({ "ok": true, "drives": [] })), ..Default::default() };
        page.open_tab("editor");
        page.info = Some(disk::engine(&["inspect", &page.target]));
        page.editor.sector = Some(disk::engine(&["read-sector", &page.target, "--lba=3"]));
        let mut h = crate::testkit::screen(page, Lang::En);
        crate::testkit::wait(&mut h, "Edit this sector");
        let set = |h: &mut egui_kittest::Harness<'static, Page>, on: bool| {
            let me = h.state().target.clone();
            h.state_mut().drives = Some(serde_json::json!({ "ok": true, "drives": [{ "index": 0, "is_system": on }] }));
            h.state_mut().target = if on { "disk:0".into() } else { me };
            h.step();
            h.step();
        };
        let me = h.state().target.clone();
        set(&mut h, true);
        h.get_by_label("Edit this sector").click();
        h.step();
        assert!(h.state().editor.edit.is_none(), "the Windows disk");
        h.state_mut().target = me;
        h.step();
        // other tests share the one job slot, and the button waits for it
        for _ in 0..400 {
            if h.state().editor.edit.is_some() {
                break;
            }
            h.get_by_label("Edit this sector").click();
            h.step();
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let text = h.state().editor.edit.clone().unwrap();
        assert_eq!((hex_bytes(&text).unwrap().len(), text.lines().count()), (512, 32));
        h.state_mut().editor.edit = Some(text[2..].into());
        crate::testkit::wait(&mut h, "there are 511 here");
        h.state_mut().editor.edit = Some(format!("AB{}", &text[2..]));
        crate::testkit::wait(&mut h, "1 bytes change");
        for _ in 0..400 {
            if h.state().review.is_some() {
                break;
            }
            if !h.state().guard.job.running() {
                h.get_by_label("Review before writing").click();
            }
            h.step();
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        crate::testkit::wait(&mut h, t.t("rescue.guard.ack"));
        assert_eq!(std::fs::read(&file).unwrap(), b, "the preview writes nothing");
        h.get_by_label(t.t("rescue.guard.ack")).click();
        h.step();
        h.step();
        write_from_screen(&mut h, &t);
        let after = std::fs::read(&file).unwrap();
        assert!(after[3 * 512] == 0xab && after.iter().filter(|b| **b != 0).count() == 1);
        let backup = h.state().review.as_ref().unwrap().done.as_ref().unwrap()["result"]["backup_file"].as_str().unwrap().to_string();
        h.get_by_label(t.t("rescue.close")).click();
        crate::testkit::wait(&mut h, "Edit this sector");
        for _ in 0..200 {
            if s(&h.state().editor.sector.as_ref().unwrap()["raw_hex"]).starts_with("ab") {
                break;
            }
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(s(&h.state().editor.sector.as_ref().unwrap()["raw_hex"]).starts_with("ab"), "read again");
        std::fs::remove_file(backup).unwrap();
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn hexadecimal() {
        assert_eq!(hex_bytes("0a FF\n1 0"), Some(vec![10, 255, 16]));
        assert_eq!((hex_bytes("0a f"), hex_bytes("0g"), hex_bytes("é0"), hex_bytes("")), (None, None, None, Some(vec![])));
    }

    #[test]
    fn diff_shows_what_changes_and_its_neighbours() {
        let a = "00".repeat(512);
        let mut b = a.clone();
        b.replace_range(200..202, "ff"); // byte 100, row 6
        assert_eq!(changed_rows(a.as_bytes(), b.as_bytes()), [5, 6, 7]);
        assert!(changed_rows(a.as_bytes(), a.as_bytes()).is_empty());
        assert_eq!(changed_rows(b"", b"00"), [0]);
    }
}
