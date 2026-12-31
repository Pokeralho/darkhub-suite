//! Disk Studio: the disks of the PC, how each one is, and what can be done with them. The first view shows and explains; each tool
//! has a view of its own. Every write goes through a review, and the disk of Windows is never written to.
use crate::disk::{self, CARVE_TYPES, Copy, Repair};
use crate::disk_map::{self, IMAGE, Piece};
use crate::engine_text::engine_text;
use crate::partition_page::Partitions;
use dh_core::drive::{self, Drive, Part, State};
use dh_core::i18n::{I18n, Lang};
use dh_core::theme::{self, P};
use dh_core::ui::{self, Ask, Job};
use dh_core::{Cx, motion, nav, sys};
use eframe::egui::{self, Align, Color32, FontId, Layout, Rect, Response, RichText, Sense, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum View {
    #[default]
    Home,
    Health,
    Surface,
    Carve,
    Image,
    Sectors,
    Parts,
    Clone,
    Restore,
    Repair,
    Editor,
}
/// The tools that only read, and the ones that change a disk.
const READ: [View; 5] = [View::Surface, View::Carve, View::Image, View::Health, View::Sectors];
const WRITE: [View; 5] = [View::Parts, View::Clone, View::Restore, View::Repair, View::Editor];
impl View {
    /// Its icon, its name and what it is for.
    fn about(self, t: &I18n) -> (&'static str, &'static str, &'static str) {
        match self {
            View::Home => ("HardDrive", "Disk Studio", ""),
            View::Surface => ("Gauge", t.tx("Testar superfície", "Test the surface"), t.tx("Procura áreas lentas ou com defeito", "Looks for slow or bad areas")),
            View::Carve => ("LifeBuoy", t.tx("Recuperar arquivos", "Recover files"), t.tx("Encontra fotos, vídeos e documentos apagados", "Finds deleted photos, videos and documents")),
            View::Image => ("Disc", t.tx("Criar imagem", "Create an image"), t.tx("Copia o disco, ou uma partição, para um arquivo", "Copies the disk, or a partition, to a file")),
            View::Health => ("Activity", t.tx("Saúde completa", "Complete health"), t.tx("Tudo o que o disco informa", "Everything the drive reports")),
            View::Sectors => ("Code", t.tx("Ver setores", "See sectors"), t.tx("O conteúdo bruto, em hexadecimal", "The raw content, in hexadecimal")),
            View::Parts => ("SlidersHorizontal", t.tx("Particionar", "Partition"), t.tx("Cria, apaga, formata e redimensiona", "Creates, deletes, formats and resizes")),
            View::Clone => ("Copy", t.tx("Clonar disco", "Clone a disk"), t.tx("Copia um disco, ou uma partição, para outro", "Copies a disk, or a partition, to another one")),
            View::Restore => ("Upload", t.tx("Restaurar imagem", "Restore an image"), t.tx("Grava um arquivo de imagem no disco", "Writes the file of an image to the disk")),
            View::Repair => ("Wrench", t.tx("Reparar tabela", "Repair the table"), t.tx("Partições perdidas, backup e inicialização", "Lost partitions, backup and startup")),
            View::Editor => ("Edit3", t.tx("Editar setores", "Edit sectors"), t.tx("Muda bytes, com revisão e backup", "Changes bytes, with review and backup")),
        }
    }
    fn copies(self) -> bool {
        matches!(self, View::Image | View::Clone | View::Restore)
    }
}

/// Why a disk is only read here.
#[derive(Clone, Copy, PartialEq, Debug)]
enum No {
    Windows,
    Efi,
    Unknown,
}
impl No {
    fn text(self, t: &I18n) -> &'static str {
        match self {
            No::Windows => t.tx("Este disco liga o Windows, então o DarkHub só o lê.", "This disk starts Windows, so DarkHub only reads it."),
            No::Efi => t.tx("Este disco tem uma partição de inicialização (EFI), então aqui ele é só lido.", "This disk has a startup partition (EFI), so here it is only read."),
            No::Unknown => t.tx("Não foi possível saber o que há neste disco, então nada é gravado nele.", "It was not possible to tell what is on this disk, so nothing is written to it."),
        }
    }
    fn short(self, t: &I18n) -> &'static str {
        match self {
            No::Windows => t.tx("Este disco liga o Windows", "This disk starts Windows"),
            No::Efi => t.tx("Tem uma partição de inicialização", "It has a startup partition"),
            No::Unknown => t.tx("Não se sabe o que há nele", "What it holds is not known"),
        }
    }
}
/// Any write at all: never on a disk that starts this Windows, by the word of the engine, which checks it again by itself. What
/// it did not list is not known. The file of an image may always be changed.
fn no_write(list: Option<&Value>, target: &str) -> Option<No> {
    disk::disk_number(target)?;
    match list.into_iter().flat_map(|l| arr(&l["drives"])).find(|d| drive_target(d) == target).map(|d| d["is_system"].as_bool()) {
        Some(Some(true)) => Some(No::Windows),
        Some(Some(false)) => None,
        _ => Some(No::Unknown),
    }
}
/// A copy over the disk, and partitioning: also never where any system may start from. Not knowing means no.
fn no_erase(list: Option<&Value>, target: &str, d: &Drive) -> Option<No> {
    no_write(list, target).or(if d.efi() { Some(No::Efi) } else { d.table.is_empty().then_some(No::Unknown) })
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
struct Surface {
    job: Job<Value>,
    result: Option<Value>,
    /// The disk it is about; the one on screen may be another. And what of it was read, in words.
    on: String,
    what: String,
}

#[derive(Default)]
struct Guard {
    /// "plan" carries the repair it was asked for.
    job: Job<(String, Option<Repair>, Value)>,
    error: String,
    saved: String,
    hits: Option<Vec<Value>>,
    /// The search was cancelled: `hits` is not all there is.
    partial: bool,
    ask: Ask<PathBuf>,
}

/// What the three tools that copy have in common.
#[derive(Default)]
struct Cloner {
    view: View,
    /// Only a partition, and not the whole disk.
    part: bool,
    form: Copy,
    /// The start of the piece that was chosen on each side.
    from: Option<u64>,
    to: Option<u64>,
    source: Option<Value>,
    target: Option<Value>,
    looked: (String, String),
    look: Job<(bool, String, Value)>,
    job: Job<Value>,
    checking: Job<(Copy, Value)>,
    checked: Option<(Copy, Value)>,
    typed: String,
    result: Option<Value>,
    ask: Ask<PathBuf>,
}

/// The answer of a check, only when it is about what is on screen: a disk, a partition or the option may have changed
/// while it ran. Without an answer the page checks again.
fn current(now: &Copy, answer: Result<(Copy, Value), ()>) -> Option<(Copy, Value)> {
    let Ok((form, v)) = answer else { return Some((now.clone(), Value::Null)) };
    let same = *now == Copy { source_id: now.source_id.clone(), target_id: now.target_id.clone(), ..form.clone() };
    same.then_some((form, v))
}

struct Carver {
    types: BTreeSet<&'static str>,
    out: Option<PathBuf>,
    ask: Ask<PathBuf>,
    found: Arc<Mutex<Vec<Value>>>,
    job: Job<Value>,
    result: Option<Value>,
    /// Disk being read or already read: the one on screen may be another.
    on: String,
    /// Where the files of that search went; another folder may be chosen since.
    went: Option<PathBuf>,
}
impl Default for Carver {
    fn default() -> Self {
        Self { types: ["jpg", "png", "heic", "avif", "pdf", "docx", "xlsx", "mp4", "mov", "3gp", "m4a"].into(), out: None, ask: Default::default(), found: Default::default(), job: Default::default(), result: None, on: String::new(), went: None }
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

/// A long work that ended while another view was open.
struct End {
    view: View,
    on: String,
    /// `None`: cancelled.
    ok: Option<bool>,
    text: String,
    folder: Option<PathBuf>,
}

#[derive(Default)]
pub struct Page {
    view: View,
    /// `list-drives` of the engine: which disks may be written to, and the identity that each one is checked by.
    drives: Option<Value>,
    /// The last list that was read well.
    last_list: Option<Value>,
    drives_job: Job<Value>,
    /// The drives that Windows had when that was asked.
    seen: Vec<(u32, String, Option<u64>)>,
    target: String,
    /// The file that was opened, shown as one more disk.
    image: String,
    ask: Ask<PathBuf>,
    /// The disk that another page asked for.
    want: Option<String>,
    /// The disk that was on screen and is gone.
    lost: String,
    info: Option<Value>,
    info_error: Option<Value>,
    info_job: Job<(String, Value)>,
    /// The start of the piece of the map that was chosen.
    piece: Option<u64>,
    surface: Surface,
    guard: Guard,
    review: Option<Review>,
    editor: Editor,
    carver: Carver,
    cloner: Cloner,
    parts: Partitions,
    ended: Option<End>,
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
/// One or many of something. `{n}` is the number.
fn count(t: &I18n, n: u64, one: &str, many: &str) -> String {
    if n == 1 { one.into() } else { many.replace("{n}", &whole(t, n)) }
}

/// Why the engine refused, in the user's language.
pub fn error_text(t: &I18n, v: &Value) -> String {
    match s(&v["code"]) {
        "access_denied" => t.tx("O Windows não deixou abrir este disco. Quase sempre outro programa está com ele: feche máquinas virtuais, backups e outros particionadores e tente de novo. O antivírus também pode bloquear.", "Windows did not let this disk be opened. Almost always another program holds it: close virtual machines, backups and other partition programs and try again. The antivirus may block it too.").into(),
        "in_use" => t.tx("Outro programa está usando este disco. Feche o que estiver aberto nele e tente de novo.", "Another program is using this disk. Close what is open on it and try again.").into(),
        "not_ready" => t.tx("O disco não está pronto. Se for um leitor de cartões, coloque o cartão; se for um disco externo, reconecte.", "The disk is not ready. If it is a card reader, insert the card; if it is an external disk, connect it again.").into(),
        "disk_mismatch" => t.t("rescue.err.disk_mismatch").into(),
        "efi_disk" => t.t("rescue.err.efi_disk").into(),
        "efi_unknown" => t.t("rescue.err.efi_unknown").into(),
        "same_disk" => t.t("rescue.err.same_disk").into(),
        "same_disk_unknown" => t.t("rescue.err.same_disk_unknown").into(),
        "busy" => format!("{}.", t.t("rescue.job.running")),
        "confirm_required" => format!("{}.", t.t("rescue.guard.type")),
        "backup_failed" => t.t("rescue.part.err.backup_failed").into(),
        "image_inside" => t.tx("A imagem está guardada no próprio disco de destino, e restaurar apagaria a imagem no meio. Copie o arquivo para outro disco e tente de novo. Nada foi gravado.", "The image is stored on the target disk itself, and restoring would erase the image halfway. Copy the file to another disk and try again. Nothing was written.").into(),
        "image_cut" => t.tx("Esta imagem está incompleta: o arquivo acaba antes do fim das partições. Restaurar daria um disco com arquivos cortados. Nada foi gravado. Use \"Só uma partição\" para o que estiver inteiro, ou abra a imagem e recupere os arquivos dela.", "This image is incomplete: the file ends before its partitions do. Restoring it would give a disk with files cut in half. Nothing was written. Use \"Only a partition\" for what is whole, or open the image and recover its files.").into(),
        "no_room" => t.tx("Não há espaço para a imagem inteira nesse lugar, ou ele usa FAT32, que não aceita arquivos de mais de 4 GB. Nada foi gravado: escolha outro lugar.", "There is no room for the whole image there, or that place uses FAT32, which does not take files over 4 GB. Nothing was written: choose another place.").into(),
        "disk_full" => t.tx("Acabou o espaço no lugar onde os arquivos são salvos, ou ele usa FAT32, que não aceita arquivos de mais de 4 GB. Escolha outro lugar.", "There is no room left where the files are saved, or that place uses FAT32, which does not take files over 4 GB. Choose another place.").into(),
        "not_found" => t.tx("O disco, a pasta ou o arquivo não foi encontrado. Ele pode ter sido desconectado ou movido.", "The disk, folder or file was not found. It may have been disconnected or moved.").into(),
        "bad_target" => t.tx("Escolha um disco da lista ou um arquivo de imagem.", "Pick a disk from the list or an image file.").into(),
        "disk_changed" => t.tx("Este número agora é de outro disco, ou o disco foi trocado. Nada foi gravado. Atualize a lista (F5) e escolha de novo.", "This number now belongs to another disk, or the disk was swapped. Nothing was written. Refresh the list (F5) and choose again.").into(),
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

fn drive_target(d: &Value) -> String {
    format!("disk:{}", n(&d["index"]))
}
/// A drive that only the engine knows.
fn plain(d: &Value) -> Drive {
    // it leaves quotes around some models
    let model = s(&d["model"]).trim_matches('"').trim();
    let number = n(&d["index"]) as u32;
    let bus = ["NVMe", "SATA", "ATA", "USB", "SAS", "SCSI", "RAID", "SD", "MMC", "UFS", "iSCSI", "Virtual"].into_iter().find(|b| b.eq_ignore_ascii_case(s(&d["bus"]))).unwrap_or("");
    let letters = arr(&d["volumes"]).iter().flat_map(|v| arr(&v["mount_points"])).filter_map(|m| s(m).strip_suffix(":\\").and_then(|l| l.chars().next()));
    let windows = std::env::var("SystemDrive").ok().and_then(|s| s.chars().next());
    Drive { model: if model.is_empty() { format!("Disk {number}") } else { model.into() }, bus, size: d["size"].as_u64(), number, parts: letters.map(|l| Part { letter: Some(l), windows: Some(l) == windows, ..Default::default() }).collect(), ..Default::default() }
}
/// What tells that a drive came, went or changed.
fn marks(l: &[Drive]) -> Vec<(u32, String, Option<u64>)> {
    l.iter().map(|d| (d.number, format!("{}{}{}", d.model, d.serial, d.letters()), d.size)).collect()
}
fn file_name(path: &str) -> String {
    Path::new(path).file_name().map_or(path.into(), |f| f.to_string_lossy().into_owned())
}
fn image_filter(d: rfd::FileDialog, t: &str) -> rfd::FileDialog {
    d.add_filter(t, &["img", "raw", "dd", "bin", "iso"]).add_filter("*", &["*"])
}
/// The place in the table, as the engine counts it, of the partition that starts there.
fn slot(info: Option<&Value>, at: Option<u64>) -> Option<u64> {
    let (info, at) = (info?, at?);
    arr(&info["layout"]).iter().find(|p| p["index"].is_number() && n(&p["start_lba"]) * n(&info["sector_size"]) == at)?["index"].as_u64()
}

/// How long is left, in words.
fn left(t: &I18n, s: u64) -> String {
    let min = s.div_ceil(60);
    match min {
        0 | 1 => t.tx("falta menos de 1 min", "less than 1 min left").into(),
        2..60 => t.tx("faltam {n} min", "{n} min left").replace("{n}", &min.to_string()),
        _ => t.tx("faltam {h} h {n} min", "{h} h {n} min left").replace("{h}", &(min / 60).to_string()).replace("{n}", &(min % 60).to_string()),
    }
}
fn took(t: &I18n, s: u64) -> String {
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min {} s", s / 60, s % 60),
        _ => format!("{} h {} min", whole(t, s / 3600), s / 60 % 60),
    }
}

/// The worst drive of the PC, for the tile of this page. Written by the thread of the sensors.
static WORST: Mutex<Option<(String, State, drive::Why)>> = Mutex::new(None);
fn worst() -> std::sync::MutexGuard<'static, Option<(String, State, drive::Why)>> {
    WORST.lock().unwrap_or_else(|e| e.into_inner())
}

impl dh_core::Page for Page {
    fn start(&mut self, _: &egui::Context) {
        dh_core::sensors::observe(|snap| {
            let now = drive::worst(&snap.drives).map(|(d, s, w)| (d.model.clone(), s, w, format!("disk:{}", d.number)));
            let mut was = worst();
            if was.as_ref().map(|w| (&w.0, w.1, w.2)) == now.as_ref().map(|w| (&w.0, w.1, w.2)) {
                return;
            }
            match &now {
                Some((model, s, why, tab)) => {
                    let text = [Lang::Pt, Lang::En].map(|l| format!("{model}: {}", why.text(&I18n::new(l))));
                    nav::note(nav::Note { id: "disk-health", icon: "HardDrive", text, page: "disk-rescue", tab: tab.clone(), bad: *s == State::Failing });
                }
                None => nav::unnote("disk-health"),
            }
            *was = now.map(|w| (w.0, w.1, w.2));
        });
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        if let Some(p) = disk::now().and_then(|n| n.event["percent"].as_f64()) {
            return Some((format!("{}%", t.num(p, 0)), P.soft));
        }
        worst().as_ref().map(|w| (w.1.word(t).into(), w.1.color()))
    }
    fn open_tab(&mut self, tab: &str) {
        self.view = match tab {
            "partitions" => View::Parts,
            "guard" | "boot" => View::Repair,
            "editor" => View::Editor,
            "sectors" => View::Sectors,
            "carve" => View::Carve,
            "surface" => View::Surface,
            "health" => View::Health,
            "clone" => View::Clone,
            "image" => View::Image,
            "restore" => View::Restore,
            _ => View::Home,
        };
        if disk::disk_number(tab).is_some() {
            self.want = Some(tab.into());
        }
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (t, ctx) = (cx.t, ui.ctx().clone());
        let typing = ctx.memory(|m| m.focused().is_some()) || egui::Popup::is_any_open(&ctx) || self.review.is_some() || self.parts.asking();
        self.collect(&ctx, t, cx);
        let cards = self.cards(cx);
        if self.view != View::Home && !typing && ui::back_keys(ui) {
            self.view = View::Home;
        }
        ui.multiply_opacity(motion::changed(&ctx, egui::Id::unique("disk view"), self.view as usize));
        let me = cards.iter().position(|d| self.target_of(d) == self.target);
        match self.view {
            View::Home => self.home(ui, cx, &cards, me),
            v => self.tool(ui, cx, &cards, me, v),
        }
        self.show_review(&ctx, t);
    }
}

impl Page {
    /// The disks to choose from: the one of Windows first, then by number. A card never changes place.
    fn cards(&self, cx: &Cx) -> Vec<Drive> {
        let mut l = cx.sensors.shared.lock().unwrap_or_else(|e| e.into_inner()).0.drives.clone();
        // once the others are there, nothing more will come about one that Windows does not list
        let asked = !l.is_empty();
        for d in self.drives.iter().flat_map(|v| arr(&v["drives"])) {
            if !l.iter().any(|x| u64::from(x.number) == n(&d["index"])) {
                l.push(Drive { asked, ..plain(d) });
            }
        }
        l.sort_by_key(|d| (!d.windows(), d.number));
        if !self.image.is_empty() {
            let size = self.info.as_ref().filter(|_| self.target == self.image).and_then(|i| i["size"].as_u64());
            l.push(Drive { model: file_name(&self.image), table: IMAGE, serial: Path::new(&self.image).parent().map_or(String::new(), |p| p.display().to_string()), number: u32::MAX, asked: true, size, ..Default::default() });
        }
        l
    }
    fn target_of(&self, d: &Drive) -> String {
        if d.table == IMAGE { self.image.clone() } else { format!("disk:{}", d.number) }
    }
    /// The model, for a sentence.
    fn name_of(&self, cards: &[Drive], target: &str) -> String {
        cards.iter().find(|d| self.target_of(d) == target).map_or_else(|| file_name(target), |d| d.model.clone())
    }
    fn no_write(&self) -> Option<No> {
        no_write(self.drives.as_ref(), &self.target)
    }

    /// Identity of the chosen disk, as the list of the engine has it.
    fn id(&self) -> String {
        self.drives.as_ref().map(|d| disk::identity(d, &self.target)).unwrap_or_default()
    }
    /// A command about the chosen disk.
    fn args(&self, cmd: &str, more: &[&str]) -> Vec<String> {
        [&[cmd, &self.target, &disk::id_arg(&self.id())], more].concat().into_iter().map(String::from).collect()
    }
    /// The disk could be read, so a tool can work on it.
    fn readable(&self) -> bool {
        self.info.is_some() && !disk::busy()
    }

    fn reload(&mut self, ctx: &egui::Context) {
        drive::again();
        self.drives_job.start(ctx, || disk::engine(&["list-drives"]));
        self.parts.forget();
        self.inspect(ctx);
    }
    fn choose(&mut self, ctx: &egui::Context, target: String) {
        // a search on the disk left behind has no screen any more, and would hold every other one
        if self.guard.job.running() && disk::now().is_some_and(|n| matches!(n.kind, "scan" | "repair")) {
            disk::cancel();
        }
        self.target = target;
        (self.info, self.info_error, self.piece, self.review) = (None, None, None, None);
        self.guard = Guard::default();
        self.editor = Editor::default();
        self.inspect(ctx);
    }
    fn inspect(&mut self, ctx: &egui::Context) {
        let target = self.target.clone();
        // a disk without an identity could be any other one by now: first the list
        if !target.is_empty() && (disk::disk_number(&target).is_none() || self.drives.is_some()) {
            let a = self.args("inspect", &[]);
            self.info_job.start(ctx, move || {
                let v = disk::engine(&a);
                (target, v)
            });
        }
    }
    fn open_image(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.image = path.display().to_string();
        self.view = View::Home;
        self.choose(ctx, self.image.clone());
    }

    /// Answers of the threads and of Windows' own windows.
    fn collect(&mut self, ctx: &egui::Context, t: &I18n, cx: &Cx) {
        let there = {
            let g = cx.sensors.shared.lock().unwrap_or_else(|e| e.into_inner());
            marks(&g.0.drives)
        };
        // a drive came or went: ask the engine again
        if (self.drives.is_none() || there != self.seen) && !self.drives_job.running() {
            self.seen = there;
            self.drives_job.start(ctx, || disk::engine(&["list-drives"]));
        }
        if let Some(r) = self.drives_job.poll() {
            self.listed(ctx, r.unwrap_or_default());
        }
        if self.target.is_empty() || self.want.is_some() {
            let cards = self.cards(cx);
            // a sector being edited is not lost because another page asked for another disk: the first view says why
            let want = self.want.take().filter(|w| self.editor.edit.is_none() && cards.iter().any(|d| self.target_of(d) == *w));
            if let Some(to) = want.or_else(|| cards.first().filter(|_| self.target.is_empty()).map(|d| self.target_of(d))) && to != self.target {
                self.choose(ctx, to);
            }
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()));
        if let Some(p) = self.ask.poll().or(dropped.filter(|p| p.is_file())) && self.editor.edit.is_none() {
            self.open_image(ctx, p);
        }
        if let Some(r) = self.info_job.poll() {
            let (target, v) = r.unwrap_or_else(|_| (self.target.clone(), Value::Null));
            if target == self.target {
                (self.info, self.info_error) = if yes(&v["ok"]) { (Some(v), None) } else { (None, Some(v)) };
            }
        }
        if let Some(r) = self.surface.job.poll() {
            let v = r.unwrap_or_default();
            self.end(View::Surface, self.surface.on.clone(), &v, None, surface_text(t, &v, &self.surface.what).0);
            self.surface.result = Some(v);
        }
        if let Some(r) = self.guard.job.poll() {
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
        if let Some(f) = self.guard.ask.poll() {
            let r = Repair::new(&self.target, &self.id(), "antes-de-restaurar", &["restore-backup", "--from", &f.display().to_string()]);
            self.plan(ctx, t.t("rescue.guard.restoreTitle").into(), r);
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
        if let Some(p) = self.carver.ask.poll() {
            self.carver.out = Some(p);
        }
        if let Some(r) = self.carver.job.poll() {
            let v = r.unwrap_or_default();
            let text = carve_text(t, &v);
            self.end(View::Carve, self.carver.on.clone(), &v, self.carver.went.clone(), text);
            self.carver.result = Some(v);
        }
        self.collect_copy(ctx, t);
    }
    /// The answer to `list-drives`. A number that went to another disk is another disk: nothing on screen is about it.
    fn listed(&mut self, ctx: &egui::Context, v: Value) {
        self.drives = Some(v.clone());
        // a list that failed says nothing: the comparison is with the last one that did not
        let old = if yes(&v["ok"]) { self.last_list.replace(v.clone()) } else { None };
        self.parts.forget(); // a drive or a partition came or went since it was read
        if arr(&v["drives"]).iter().any(|d| plain(d).model == self.lost) {
            self.lost.clear(); // it is back
        }
        let swapped = |t: &str| old.as_ref().is_some_and(|o| yes(&o["ok"]) && yes(&v["ok"]) && disk::identity(o, t) != disk::identity(&v, t));
        if !self.cloner.job.running() && (swapped(&self.cloner.form.source) || swapped(&self.cloner.form.target)) {
            self.cloner = Cloner::default();
        }
        for on in [&mut self.surface.on, &mut self.carver.on] {
            if swapped(on) {
                on.clear();
            }
        }
        if swapped(&self.target) {
            self.parts = Partitions::default();
            let gone = disk::identity(&v, &self.target).is_empty();
            if gone {
                self.lost = arr(&old.unwrap_or_default()["drives"]).iter().find(|d| drive_target(d) == self.target).map(|d| plain(d).model).unwrap_or_default();
            }
            // the tool was open for that disk: it does not go on with another one
            if gone && !self.cloner.job.running() {
                self.view = View::Home;
            }
            let now = if gone { String::new() } else { self.target.clone() };
            self.choose(ctx, now);
        } else if self.info.is_none() && self.info_error.is_none() && !self.info_job.running() {
            self.inspect(ctx);
        }
    }
    /// Keeps the end of a long work for whoever is not looking at it.
    fn end(&mut self, view: View, on: String, v: &Value, folder: Option<PathBuf>, text: String) {
        let ok = if yes(&v["cancelled"]) || v["complete"] == false { None } else { Some(yes(&v["ok"]) && v["verified"] != false) };
        self.ended = (self.view != view).then_some(End { view, on, ok, text, folder });
    }

    // ---------------------------------------------------------------- first view

    fn home(&mut self, ui: &mut Ui, cx: &Cx, cards: &[Drive], me: Option<usize>) {
        let (t, ctx) = (cx.t, ui.ctx().clone());
        ui::head(ui, t, |ui| {
            if ui::again(ui, t, self.info_job.running() || self.drives_job.running()) {
                self.reload(&ctx);
            }
            if ui::act(ui, "Disc", t.t("rescue.openImage"), !self.ask.running() && self.editor.edit.is_none()).clicked() {
                let name = t.t("rescue.clone.srcImage").to_string();
                self.ask.open(&ctx, move |d| image_filter(d, &name).pick_file());
            }
        });
        self.banner(ui, t, cards);
        if let Some(d) = self.drives.as_ref().filter(|d| !yes(&d["ok"])) {
            ui::notice(ui, P.bad, &error_text(t, d));
        }
        if !self.lost.is_empty() {
            let text = t.tx("{x} foi desconectado.", "{x} was disconnected.").replace("{x}", &self.lost);
            if closing(ui, t, P.warn, "AlertTriangle", &text) {
                self.lost.clear();
            }
        }
        // more than two: each one says the same in half the height, so the tools stay in sight
        let whole = cards.len() <= 2;
        if cards.is_empty() {
            if self.drives.is_some() && !self.drives_job.running() && cx.sensors.now() > 5.0 {
                ui::empty(ui, "HardDrive", t.tx("Nenhum disco encontrado", "No disk found"), t.tx("O Windows não listou nenhum disco. Conecte um, ou abra o arquivo de uma imagem.", "Windows did not list any disk. Connect one, or open the file of an image."), |ui| {
                    if ui::act(ui, "RefreshCw", t.tx("Procurar de novo", "Look again"), true).clicked() {
                        self.reload(&ctx);
                    }
                });
                return;
            }
            ui::grid(ui, 400.0, 2, |ui, _| disk_map::ghost(ui, true));
        }
        if self.editor.edit.is_some() {
            ui.horizontal(|ui| {
                ui::help(ui, t.tx("Há um setor sendo editado. Para trocar de disco, grave ou descarte antes.", "A sector is being edited. To change disk, write it or discard it first."));
                if ui::more(ui, t.tx("Voltar à edição", "Back to the edit")).clicked() {
                    self.view = View::Editor;
                }
            });
        }
        let mut pick = None;
        let free = self.editor.edit.is_none();
        ui.add_enabled_ui(free, |ui| disk_map::cells(ui, 400.0, cards.len(), |ui, i| {
            let (d, on) = (&cards[i], me == Some(i));
            let r = disk_map::drive_card(ui, cx, d, on, whole);
            if d.table == IMAGE {
                let at = Rect::from_min_size(r.rect.right_top() + vec2(-46.0, 12.0), vec2(30.0, 28.0));
                if ui::icon_button(&mut ui.new_child(UiBuilder::new().id_salt("close").max_rect(at)), "X", t.tx("Fechar a imagem", "Close the image")).clicked() {
                    pick = Some(None);
                }
            }
            if r.clicked() && pick.is_none() {
                pick = Some(Some(i));
            }
        }));
        match pick {
            Some(None) => {
                self.image.clear();
                self.choose(&ctx, String::new());
                return;
            }
            Some(i) if i == me && i.is_some_and(|i| cards[i].table != IMAGE) => self.view = View::Health,
            Some(Some(i)) if Some(i) != me => {
                let to = self.target_of(&cards[i]);
                self.choose(&ctx, to);
            }
            _ => {}
        }
        match me.map(|i| &cards[i]) {
            Some(d) => self.map_card(ui, t, d),
            None => { ui::skeleton(ui, vec2(ui.available_width(), 150.0)); }
        }
        self.tools(ui, t, cards, me);
    }

    /// The pieces of a disk: from Windows, which knows letters and free space, or from the engine for the file of an image.
    fn pieces(&self, d: &Drive) -> Option<Vec<Piece>> {
        if d.table == IMAGE || d.table.is_empty() {
            return self.info.as_ref().map(disk_map::of_engine);
        }
        Some(disk_map::pieces(&d.parts, d.size.unwrap_or(0)))
    }
    /// The map as something to choose from. `whole`: what choosing nothing means.
    fn choose_piece(&mut self, ui: &mut Ui, t: &I18n, d: &Drive) -> Option<Piece> {
        match self.pieces(d) {
            Some(l) if !l.is_empty() => {
                if let Some(at) = disk_map::map(ui, t, &l, self.piece, true) {
                    self.piece = (self.piece != Some(at)).then_some(at);
                }
                l.into_iter().find(|p| self.piece == Some(p.offset))
            }
            Some(_) => {
                ui::help(ui, t.t("rescue.map.empty"));
                None
            }
            None if self.info_error.is_some() => None,
            None => {
                ui::skeleton(ui, vec2(ui.available_width(), disk_map::MAP));
                None
            }
        }
    }

    fn map_card(&mut self, ui: &mut Ui, t: &I18n, d: &Drive) {
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                ui::section(ui, t.tx("Mapa do disco", "Map of the disk"));
                ui::help(ui, &d.model);
                if let Some(l) = self.pieces(d) {
                    ui::at_right(ui, |ui| disk_map::legend(ui, t, &l));
                }
            });
            if let Some(p) = self.choose_piece(ui, t, d) {
                self.piece_line(ui, t, d, &p);
                line(ui);
            }
            self.table_line(ui, t);
        });
    }
    /// What the chosen piece is, and what can be done with it.
    fn piece_line(&mut self, ui: &mut Ui, t: &I18n, d: &Drive, p: &Piece) {
        let sector = self.info.as_ref().map(|i| n(&i["sector_size"])).filter(|s| *s > 0);
        let part = p.part.as_ref();
        let mut l = vec![];
        if let Some(x) = part {
            l.extend([disk_map::role_name(t, x.role).to_string(), x.fs.clone()]);
        }
        l.push(t.bytes(p.size as f64));
        if let Some(f) = part.and_then(|x| x.free) {
            l.push(t.tx("{n} livres", "{n} free").replace("{n}", &t.bytes(f as f64)));
        }
        if part.is_some_and(|x| x.active) {
            l.push(t.t("rescue.active").into());
        }
        if let Some(x) = part.filter(|x| x.number > 0) {
            l.push(t.tx("partição {n}", "partition {n}").replace("{n}", &x.number.to_string()));
        }
        l.extend(sector.map(|s| format!("LBA {}", whole(t, p.offset / s))));
        l.retain(|s| !s.is_empty());
        let mut go = None;
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 36.0), Layout::left_to_right(Align::Center), |ui| {
            ui::at_right(ui, |ui| {
                if d.table != IMAGE && no_erase(self.drives.as_ref(), &self.target, d).is_none() {
                    go = ui::act(ui, "SlidersHorizontal", if part.is_some() { View::Parts.about(t).1 } else { t.t("rescue.part.op.create") }, true).clicked().then_some(View::Parts);
                }
                if part.is_none() {
                    return;
                }
                if ui::act(ui, "LifeBuoy", t.tx("Recuperar daqui", "Recover from here"), true).clicked() {
                    go = Some(View::Carve);
                }
                if ui::act(ui, "Gauge", t.tx("Testar", "Test"), true).clicked() {
                    go = Some(View::Surface);
                }
                if let Some(c) = part.and_then(|x| x.letter) && ui::act(ui, "FolderOpen", t.t("rescue.open"), true).clicked() {
                    sys::open_path(Path::new(&format!("{c}:\\")));
                }
            });
            ui::lines(ui, &disk_map::title(t, p), &l.join("  ·  "));
        });
        if let Some(v) = go {
            self.enter(v);
        }
    }
    /// How the table of partitions is, and the way to it.
    fn table_line(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::left_to_right(Align::Center), |ui| match (&self.info, &self.info_error) {
            (Some(i), _) => {
                let bad = arr(&i["problems"]).first().map(|p| engine_text(t, s(p)));
                let none = s(&i["scheme"]) == "none";
                let open = ui::at_right(ui, |ui| match &bad {
                    Some(_) => ui::act(ui, "Wrench", if none { t.tx("Procurar partições perdidas", "Look for lost partitions") } else { t.tx("Ver reparo", "See the repair") }, true).clicked(),
                    None => ui::more(ui, t.tx("Tabela e backup", "Table and backup")).clicked(),
                });
                let (icon, tint) = if bad.is_some() { ("AlertTriangle", P.warn) } else { ("CheckCircle", P.ok) };
                ui::icon(ui, icon, 15.0, tint);
                let text = bad.unwrap_or_else(|| format!("{}  ·  {}", t.t("rescue.health.tableOk").trim_end_matches('.'), s(&i["scheme"]).to_uppercase()));
                ui.add(egui::Label::new(RichText::new(text).size(12.5).color(P.soft)).truncate());
                if open {
                    self.view = View::Repair;
                }
            }
            (None, Some(e)) => {
                let text = error_text(t, e);
                if ui::at_right(ui, |ui| ui::act(ui, "RefreshCw", t.tx("Tentar de novo", "Try again"), true).clicked()) {
                    self.inspect(&ctx);
                }
                ui::icon(ui, "AlertCircle", 15.0, P.warn);
                ui.add(egui::Label::new(RichText::new(text).size(12.5).color(P.soft)).wrap()); // what to do about it is at the end
            }
            _ => {
                ui::spinner(ui);
                ui::help(ui, t.tx("Conferindo a tabela de partições...", "Checking the partition table..."));
            }
        });
    }

    fn tools(&mut self, ui: &mut Ui, t: &I18n, cards: &[Drive], me: Option<usize>) {
        let d = me.map(|i| &cards[i]);
        let mut go = None;
        group(ui, "ShieldCheck", t.tx("Só leitura, sem risco", "Read only, no risk"));
        disk_map::cells(ui, TOOL_WIDE, READ.len(), |ui, i| {
            // the file of an image has no health of its own
            let off = (READ[i] == View::Health && d.is_some_and(|d| d.table == IMAGE)).then(|| t.tx("Uma imagem não tem saúde", "An image has no health"));
            if tool(ui, t, READ[i], d.is_some(), off).clicked() {
                go = Some(READ[i]);
            }
        });
        // until the engine says which disks start Windows, what Windows says is enough to draw
        let list = self.drives.as_ref();
        let why = |d: &Drive| if list.is_none() { (d.windows() || d.efi()).then_some(No::Windows) } else { no_write(list, &self.target_of(d)) };
        if !cards.is_empty() && cards.iter().all(|d| why(d).is_some()) {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui::icon(ui, "Lock", 16.0, P.muted);
                ui.add_space(2.0);
                let known = cards.iter().all(|d| why(d) == Some(No::Windows));
                ui.add(egui::Label::new(RichText::new(if known { t.tx("Os discos deste PC ligam o Windows, então aqui o DarkHub só os lê. Conecte outro disco para clonar, restaurar ou particionar.", "The disks of this PC start Windows, so here DarkHub only reads them. Connect another disk to clone, restore or partition.") } else { t.tx("Sem saber qual é o disco do Windows, o DarkHub não grava em nenhum. Atualize (F5) para tentar de novo.", "Without knowing which disk holds Windows, DarkHub writes to none. Refresh (F5) to try again.") }).size(12.5).color(P.soft)).wrap());
            });
        } else {
            group(ui, "Edit3", t.tx("Mudam o disco", "These change the disk"));
            let can_copy = cards.iter().any(|d| d.table != IMAGE && no_erase(list, &self.target_of(d), d).is_none());
            disk_map::cells(ui, TOOL_WIDE, WRITE.len(), |ui, i| {
                let v = WRITE[i];
                let off = d.and_then(|d| match v {
                    View::Parts if d.table == IMAGE => Some(t.tx("Não vale para uma imagem", "Not for an image")),
                    View::Parts => no_erase(list, &self.target, d).map(|n| n.short(t)),
                    View::Clone | View::Restore => (!can_copy).then(|| t.tx("Nenhum disco pode ser apagado", "No disk may be erased")),
                    _ => no_write(list, &self.target).map(|n| n.short(t)),
                });
                if tool(ui, t, v, d.is_some(), off).clicked() {
                    go = Some(v);
                }
            });
        }
        if let Some(v) = go {
            self.enter(v);
        }
    }
    /// Opens a tool on the disk of the screen.
    fn enter(&mut self, v: View) {
        self.view = v;
        if self.ended.as_ref().is_some_and(|e| e.view == v) {
            self.ended = None;
        }
    }

    // ---------------------------------------------------------------- what every tool has

    fn tool(&mut self, ui: &mut Ui, cx: &Cx, cards: &[Drive], me: Option<usize>, v: View) {
        let (t, ctx) = (cx.t, ui.ctx().clone());
        let (icon, name, about) = v.about(t);
        let (mut to, mut again) = (None, false);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 52.0), Layout::left_to_right(Align::Center), |ui| {
            if !v.copies() {
                let free = self.editor.edit.is_none();
                to = ui::at_right(ui, |ui| ui.add_enabled_ui(free, |ui| {
                    again = ui::again(ui, t, self.info_job.running() || self.drives_job.running()) && free;
                    chooser(ui, t, "disk", cards, me, vec2(330.0, 50.0), |d| if v == View::Editor { no_write(self.drives.as_ref(), &self.target_of(d)) } else { None })
                }).inner);
            }
            if ui::icon_button(ui, "ArrowLeft", t.tx("Voltar", "Back")).clicked() {
                self.view = View::Home;
            }
            ui::glyph(ui, icon, ui::here(ui.ctx()).tint, 44.0);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.add_space(6.0);
                ui.label(RichText::new(name).font(theme::display(19.0)).color(P.strong));
                ui.add(egui::Label::new(RichText::new(about).size(12.5).color(P.muted)).truncate());
            });
        });
        ui.add_space(8.0);
        if again {
            self.reload(&ctx);
        }
        if let Some(i) = to.filter(|i| Some(*i) != me) {
            let to = self.target_of(&cards[i]);
            self.choose(&ctx, to);
            return;
        }
        self.banner(ui, t, cards);
        if v.copies() {
            return self.copy(ui, t, cards, v);
        }
        let Some(d) = me.map(|i| &cards[i]) else {
            ui::skeleton(ui, vec2(ui.available_width(), 180.0));
            return;
        };
        if let Some(e) = self.info_error.clone().filter(|_| v != View::Health) {
            let text = error_text(t, &e);
            if ui::waiting(ui, t, Some(&text), 0, 0.0) {
                self.inspect(&ctx);
            }
            ui.add_space(4.0);
        }
        let no = match v {
            View::Parts if d.table != IMAGE => no_erase(self.drives.as_ref(), &self.target, d),
            View::Repair | View::Editor => self.no_write(),
            _ => None,
        };
        if let Some(no) = no.filter(|_| self.drives.is_some()) {
            ui.horizontal(|ui| {
                ui::icon(ui, "Lock", 15.0, P.muted);
                ui.label(RichText::new(no.text(t)).color(P.soft));
            });
            ui.add_space(4.0);
        }
        match v {
            View::Health => self.health(ui, cx, d),
            View::Surface => self.surface(ui, t, d),
            View::Carve => self.carve(ui, t, d),
            View::Parts => {
                self.parts.show(ui, t, (d.table != IMAGE).then_some(d));
                if std::mem::take(&mut self.parts.changed) {
                    self.reload(&ctx);
                }
            }
            View::Repair => self.repair(ui, t),
            _ => self.sectors(ui, t, v == View::Editor),
        }
    }

    /// The long work that is going on, on every view, and its end for whoever was not looking.
    fn banner(&mut self, ui: &mut Ui, t: &I18n, cards: &[Drive]) {
        if let Some(j) = disk::now().filter(|j| !matches!(j.kind, "repair" | "partition")) {
            let (view, what) = match j.kind {
                "surface" => (View::Surface, t.tx("Testando a superfície", "Testing the surface")),
                "carve" => (View::Carve, t.tx("Procurando arquivos", "Looking for files")),
                "scan" => (View::Repair, t.tx("Procurando partições perdidas", "Looking for lost partitions")),
                _ => (self.cloner.view, match s(&j.event["phase"]) {
                    "" => t.tx("Preparando a cópia", "Preparing the copy"),
                    "verify" => t.tx("Conferindo a cópia", "Checking the copy"),
                    _ if self.cloner.view == View::Restore => t.tx("Restaurando a imagem em", "Restoring the image to"),
                    _ if self.cloner.view == View::Image => t.tx("Criando a imagem", "Creating the image"),
                    _ => t.tx("Clonando para", "Cloning to"),
                }),
            };
            let done = j.event["percent"].as_f64();
            let mut l = vec![];
            if let Some(p) = done {
                l.push(format!("{}%", t.num(p, 1)));
                l.push(format!("{} / {}", size(t, &j.event["bytes"]), size(t, &j.event["total"])));
                l.push(format!("{}/s", size(t, &j.event["speed_bps"])));
                l.push(left(t, n(&j.event["eta_s"])));
            }
            if j.kind == "carve" {
                // the list on the screen stops at some thousands, and the engine goes on counting
                let found = n(&j.event["files"]).max(self.carver.found.lock().unwrap_or_else(|e| e.into_inner()).len() as u64);
                l.push(count(t, found, t.tx("1 arquivo encontrado", "1 file found"), t.tx("{n} arquivos encontrados", "{n} files found")));
            }
            let on = self.name_of(cards, &j.on);
            let tint = ui::here(ui.ctx()).tint;
            let r = strip(ui, "job", Some((what, tint)), |ui| {
                ui::at_right(ui, |ui| {
                    if ui::act(ui, "X", t.t("rescue.cancel"), true).clicked() {
                        disk::cancel();
                    }
                });
                ui::spinner(ui);
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 5.0;
                    ui.add_space(5.0);
                    let wide = ui.available_width();
                    // the sizes and the speed go first when there is little room, and the disk keeps some for its name
                    let long = |s: &str, font| ui::text_in(ui, s, font, P.soft, f32::INFINITY, 1).size().x;
                    while l.len() > 2 && long(what, theme::medium(13.0)) + long(&l.join(" · "), theme::mono(11.5)) + 120.0 > wide {
                        l.remove(1);
                    }
                    ui.horizontal(|ui| {
                        ui::at_right(ui, |ui| ui.label(RichText::new(l.join(" · ")).font(theme::mono(11.5)).color(P.soft)));
                        ui.label(RichText::new(what).font(theme::medium(13.0)).color(P.strong));
                        ui.add(egui::Label::new(RichText::new(on).size(12.5).color(P.muted)).truncate());
                    });
                    ui::bar(ui, done.unwrap_or(0.0) as f32 / 100.0, tint, wide);
                });
            });
            if r.clicked() {
                self.view = view;
            }
            ui.ctx().request_repaint_after(Duration::from_millis(250));
            return;
        }
        let Some(e) = &self.ended else { return };
        let (icon, tint) = match e.ok {
            Some(true) => ("CheckCircle", P.ok),
            Some(false) => ("XCircle", P.bad),
            None => ("AlertTriangle", P.warn),
        };
        let (mut close, mut open, view) = (false, false, e.view);
        let r = strip(ui, "end", Some((&e.text, tint)), |ui| {
            ui::at_right(ui, |ui| {
                close = ui::icon_button(ui, "X", t.t("rescue.close")).clicked();
                open = ui::act(ui, view.about(t).0, t.tx("Ver o resultado", "See the result"), true).clicked();
                if let Some(d) = &e.folder && e.ok == Some(true) && ui::act(ui, "FolderOpen", t.tx("Abrir a pasta", "Open the folder"), true).clicked() {
                    sys::open_path(d);
                }
            });
            ui::icon(ui, icon, 20.0, tint);
            ui.add_space(4.0);
            ui::lines(ui, &e.text, &format!("{}  ·  {}", view.about(t).1, self.name_of(cards, &e.on)));
        });
        if open || r.clicked() {
            self.enter(view);
        } else if close {
            self.ended = None;
        }
    }

    // ---------------------------------------------------------------- health

    fn health(&mut self, ui: &mut Ui, cx: &Cx, d: &Drive) {
        let t = cx.t;
        if d.table == IMAGE {
            ui::help(ui, t.t("rescue.smart.image"));
            return;
        }
        let ((state, why), smart) = (d.state(), d.smart.clone().unwrap_or_default());
        let mut tall = 0.0;
        disk_map::cells(ui, 400.0, 2, |ui, i| {
            if i == 1 {
                return disk_map::activity(ui, cx, d, tall);
            }
            ui::card(ui, |ui| ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(104.0), Sense::hover());
                disk_map::health_ring(ui, t, d, r, 0.0);
                ui.add_space(14.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.add_space(if why.len() > 2 { 0.0 } else { 14.0 });
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 4.5, state.color());
                        ui.label(RichText::new(if d.asked { state.word(t) } else { t.tx("Lendo a saúde...", "Reading its health...") }).font(theme::display(21.0)).color(P.strong));
                    });
                    for w in &why {
                        ui.label(RichText::new(w.text(t)).color(P.text));
                    }
                    match (disk_map::advice(t, d), state) {
                        _ if !d.asked => ui::help(ui, t.tx("Leva alguns segundos.", "It takes a few seconds.")),
                        (Some(a), _) => ui.label(RichText::new(a).font(theme::semibold(13.5)).color(P.strong)),
                        (None, State::Healthy) => ui::help(ui, t.tx("Nenhum problema nos contadores deste disco.", "No problem in the counters of this drive.")),
                        _ => ui::help(ui, t.tx("Sem esses contadores não dá para saber. Faça o teste de superfície e mantenha um backup.", "Without those counters there is no way to know. Run the surface test and keep a backup.")),
                    };
                    ui::help(ui, &[disk_map::line(t, d), match d.ssd { Some(true) => "SSD".into(), Some(false) => "HDD".into(), None => String::new() }, d.firmware.clone()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ·  "));
                });
            }));
            tall = ui.min_rect().height();
        });
        let (hot, limits) = disk_map::heat(t, d);
        let days = |h: u64| if h < 48 { String::new() } else if h < 17_520 { t.tx("{n} dias ao todo", "{n} days in all").replace("{n}", &whole(t, h / 24)) } else { t.tx("{n} anos ao todo", "{n} years in all").replace("{n}", &t.num(h as f64 / 8760.0, 1)) };
        let unknown = t.tx("este disco não informa", "this drive does not say");
        let teal = theme::part::disk();
        let mut l: Vec<(&'static str, Color32, &str, String, String)> = vec![
            ("Thermometer", if hot >= State::Attention { hot.color() } else { theme::part::heat() }, t.tx("Temperatura", "Temperature"), d.temp.map_or("--".into(), |v| format!("{} °C", t.num(v.into(), 0))), if d.temp.is_some() { t.tx("limites {a} e {b} °C", "limits {a} and {b} °C").replace("{a}", &t.num(d.limits().0.into(), 0)).replace("{b}", &t.num(d.limits().1.into(), 0)) } else { unknown.into() }),
            ("Clock", teal, t.tx("Tempo ligado", "Time on"), smart.hours.map_or("--".into(), |h| format!("{} h", whole(t, h))), smart.hours.map_or(unknown.into(), days)),
            ("Edit3", teal, t.tx("Dados gravados", "Data written"), smart.written.map_or("--".into(), |b| disk_map::thousands(t, b)), if smart.written.is_some() { t.tx("desde novo", "since it was new").into() } else { unknown.into() }),
        ];
        if let Some(b) = smart.read {
            l.push(("Eye", teal, t.tx("Dados lidos", "Data read"), disk_map::thousands(t, b), t.tx("desde novo", "since it was new").into()));
        }
        if let Some(c) = smart.cycles {
            l.push(("Power", teal, t.tx("Vezes ligado", "Times turned on"), whole(t, c), String::new()));
        }
        if let Some((left, least)) = smart.spare {
            l.push(("Layers", if left < least { P.bad } else { teal }, t.tx("Blocos de reserva", "Spare blocks"), format!("{left}%"), t.tx("o mínimo é {n}%", "the least is {n}%").replace("{n}", &least.to_string())));
        }
        if d.ssd == Some(false) {
            for (v, name) in [(smart.moved, t.tx("Setores trocados", "Replaced sectors")), (smart.waiting, t.tx("Setores difíceis de ler", "Sectors hard to read")), (smart.lost, t.tx("Setores perdidos", "Lost sectors"))] {
                if let Some(v) = v {
                    l.push(("LayoutGrid", if v > 0 { P.warn } else { teal }, name, whole(t, v), String::new()));
                }
            }
        }
        if let Some(c) = smart.errors {
            l.push(("AlertCircle", teal, t.tx("Erros de leitura", "Read errors"), whole(t, c), t.tx("dados que não voltaram inteiros", "data that did not come back whole").into()));
        }
        if let Some(c) = smart.cable {
            l.push(("Plug", teal, t.tx("Erros no cabo", "Cable errors"), whole(t, c), t.tx("se subir, troque o cabo", "if it goes up, change the cable").into()));
        }
        if let Some(c) = smart.unsafe_off {
            l.push(("Zap", teal, t.tx("Quedas de energia", "Power cuts"), whole(t, c), t.tx("desligou sem aviso", "it went off without warning").into()));
        }
        disk_map::cells(ui, 190.0, l.len(), |ui, i| {
            let (icon, tint, name, value, detail) = &l[i];
            let r = disk_map::number(ui, icon, *tint, name, value, detail);
            if i == 0 && d.temp.is_some() {
                r.on_hover_text(&limits);
            }
        });
        if d.temps.len() > 1 {
            ui::card(ui, |ui| {
                ui::section(ui, t.tx("Termômetros de dentro", "Thermometers inside"));
                ui::help(ui, t.tx("O primeiro é o que vale para os limites. Os outros medem um ponto só, e é normal um deles ser bem mais quente.", "The first one is what the limits are about. The others measure a single point, and it is normal for one to be much hotter."));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 26.0;
                    for (i, v) in d.temps.iter().enumerate() {
                        ui::stat(ui, &format!("{} {}", t.tx("Ponto", "Point"), i + 1), &format!("{} °C", t.num((*v).into(), 0)), P.strong);
                    }
                });
            });
        }
        if !smart.table.is_empty() {
            ui::card(ui, |ui| ui::fold(t.tx("Todos os contadores (SMART)", "All the counters (SMART)")).id_salt("smart").show(ui, |ui| {
                egui::Grid::new("smart").num_columns(5).spacing([26.0, 6.0]).striped(true).show(ui, |ui| {
                    for h in ["#", t.tx("Contador", "Counter"), t.tx("Valor", "Value"), t.tx("Pior", "Worst"), t.tx("Número do disco", "Number of the drive")] {
                        ui.label(RichText::new(h).size(11.5).color(P.muted));
                    }
                    ui.end_row();
                    for (id, value, worst, raw) in &smart.table {
                        ui.label(RichText::new(id.to_string()).font(theme::mono(12.0)).color(P.muted));
                        ui.label(counter(t, *id));
                        for v in [u64::from(*value), u64::from(*worst), *raw] {
                            ui.label(RichText::new(whole(t, v)).font(theme::mono(12.0)));
                        }
                        ui.end_row();
                    }
                });
            }));
        }
        let mut who = vec![(t.tx("Modelo", "Model").to_string(), d.model.clone()), (t.tx("Número de série", "Serial number").into(), d.serial.clone()), ("Firmware".into(), d.firmware.clone()), (t.tx("Tabela de partições", "Partition table").into(), d.table.into())];
        if let Some(i) = &self.info {
            let guid = [&i["gpt"]["primary"]["disk_guid"], &i["gpt"]["backup"]["disk_guid"]].into_iter().map(s).find(|x| !x.is_empty());
            let mark = Some(s(&i["mbr"]["disk_signature"])).filter(|x| x.bytes().any(|b| b != b'0'));
            who.extend(guid.map(|x| (t.tx("GUID do disco", "Disk GUID").into(), x.into())).or(mark.map(|x| (t.tx("Assinatura do disco", "Disk signature").into(), x.into()))));
            who.push((t.tx("Setores", "Sectors").into(), t.tx("{n} de {b} bytes", "{n} of {b} bytes").replace("{n}", &whole(t, n(&i["total_sectors"]))).replace("{b}", &whole(t, n(&i["sector_size"])))));
        }
        ui::card(ui, |ui| ui::facts(ui, "who", &who));
    }

    // ---------------------------------------------------------------- surface

    /// The map to choose where a tool works, and what is chosen in words. The place is empty for the whole disk.
    fn place(&mut self, ui: &mut Ui, t: &I18n, d: &Drive, title: &str) -> Option<Piece> {
        ui.horizontal(|ui| {
            ui::section(ui, title);
            if let Some(l) = self.pieces(d) {
                ui::at_right(ui, |ui| disk_map::legend(ui, t, &l));
            }
        });
        let p = self.choose_piece(ui, t, d).filter(|p| p.part.is_some());
        ui.horizontal(|ui| {
            if ui::pick(ui, p.is_none(), t.t("rescue.surface.whole")).clicked() {
                self.piece = None;
            }
            match &p {
                Some(p) => { ui::pick(ui, true, disk_map::title(t, p)); }
                None if self.pieces(d).is_some_and(|l| !l.is_empty()) => { ui::help(ui, t.tx("ou clique em uma partição do mapa", "or click a partition of the map")); }
                None => {}
            }
        });
        p
    }

    fn surface(&mut self, ui: &mut Ui, t: &I18n, d: &Drive) {
        let ctx = ui.ctx().clone();
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            let p = self.place(ui, t, d, t.tx("Onde testar", "Where to test"));
            let part = slot(self.info.as_ref(), p.as_ref().map(|p| p.offset));
            ui.horizontal(|ui| {
                if ui::go(ui, "Gauge", t.tx("Começar o teste", "Start the test"), self.readable() && (p.is_none() || part.is_some())).clicked() {
                    let mut a = self.args("surface-test", &[]);
                    a.extend(part.iter().flat_map(|i| ["--part".into(), i.to_string()]));
                    let on = self.target.clone();
                    self.surface.on = on.clone();
                    self.surface.what = p.as_ref().map_or_else(|| d.size.map(|s| disk_map::thousands(t, s)).unwrap_or_default(), |p| t.bytes(p.size as f64));
                    self.surface.result = None;
                    self.surface.job.start(&ctx, move || disk::stream("surface", &on, &a, |_| {}));
                }
                ui::help(ui, t.tx("Só lê: mede quanto demora cada pedaço. O PC pode ser usado durante o teste.", "It only reads, and measures how long each piece takes. The PC can be used during the test."));
            });
        });
        let live = disk::now().filter(|j| j.kind == "surface" && j.on == self.target).map(|j| j.event);
        let mine = self.surface.result.as_ref().filter(|_| self.surface.on == self.target);
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            if let Some(v) = mine.filter(|_| live.is_none()) {
                let (text, state) = surface_text(t, v, &self.surface.what);
                ui.horizontal(|ui| {
                    ui::icon(ui, if state == State::Healthy { "CheckCircle" } else { "AlertTriangle" }, 18.0, state.color());
                    ui.label(RichText::new(text).font(theme::semibold(14.0)).color(P.strong));
                });
                if n(&v["bad"]) > 0 {
                    ui.label(RichText::new(t.tx("Copie o que importa para outro disco: um disco com áreas perdidas costuma piorar.", "Copy what matters to another disk: a disk with lost areas usually gets worse.")).color(P.soft));
                }
            }
            let shown = live.as_ref().map(|v| (v, "map_bytes", "total")).or(mine.map(|v| (v, "bytes_tested", "bytes_total")));
            let map = shown.and_then(|(v, done, total)| Some((v["map"].as_str()?, n(&v[done]) as f64 / n(&v[total]).max(1) as f64)));
            let (map, done) = map.unwrap_or(("", 0.0));
            blocks(ui, t, map, done);
            if let Some(v) = mine.filter(|v| live.is_none() && v["max_latency_ms"].is_number()) {
                ui::help(ui, &format!("{} {}  ·  {} {} ms", whole(t, n(&v["blocks"])), t.t("rescue.surface.blocks"), t.t("rescue.surface.max"), t.num(v["max_latency_ms"].as_f64().unwrap_or(0.0), 1)));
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

    fn repair(&mut self, ui: &mut Ui, t: &I18n) {
        let Some(i) = self.info.clone() else {
            if self.info_error.is_none() {
                ui::skeleton(ui, vec2(ui.available_width(), 220.0));
            }
            return;
        };
        let ctx = ui.ctx().clone();
        let idle = !self.guard.job.running() && !disk::busy();
        let (target, id) = (self.target.clone(), self.id());
        let (scheme, problems) = (s(&i["scheme"]), arr(&i["problems"]));
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.horizontal(|ui| {
                ui::section(ui, t.tx("Tabela de partições", "Partition table"));
                ui::tip(ui, t.t("rescue.guard.help"));
            });
            // where the disk keeps its table: the start and, for a GPT, also the end
            let (good, broken) = (t.tx("Íntegro", "Intact"), t.tx("Danificado", "Damaged"));
            let gpt = |c: &Value| if !yes(&c["present"]) { (t.tx("Não há", "None"), if scheme == "gpt" { State::Failing } else { State::Unknown }) } else if yes(&c["valid"]) { (good, State::Healthy) } else { (broken, if scheme == "mbr" { State::Unknown } else { State::Failing }) };
            let mbr = if yes(&i["mbr"]["signature_ok"]) { (good, State::Healthy) } else { (broken, State::Failing) };
            let l = [(t.tx("MBR, no primeiro setor", "MBR, in the first sector"), mbr), (t.tx("GPT, no começo do disco", "GPT, at the start of the disk"), gpt(&i["gpt"]["primary"])), (t.tx("Cópia do GPT, no fim", "Copy of the GPT, at the end"), gpt(&i["gpt"]["backup"]))];
            ui::grid(ui, 220.0, l.len(), |ui, n| {
                let (name, (word, state)) = l[n];
                let icon = match state { State::Healthy => "CheckCircle", State::Unknown => "Minus", _ => "XCircle" };
                ui.painter().rect_filled(ui.available_rect_before_wrap().with_max_y(ui.cursor().top() + 52.0), 10.0, P.raised.gamma_multiply(0.6));
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 52.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.add_space(14.0);
                    ui::icon(ui, icon, 18.0, state.color());
                    ui.add_space(4.0);
                    ui::lines(ui, name, word);
                });
            });
            if problems.is_empty() {
                ui.label(RichText::new(t.tx("Está tudo certo, não há o que reparar.", "All good, there is nothing to repair.")).font(theme::medium(13.5)).color(P.strong));
            }
            for p in problems {
                ui.horizontal(|ui| {
                    ui::icon(ui, "AlertTriangle", 15.0, P.warn);
                    ui.add(egui::Label::new(engine_text(t, s(p))).wrap());
                });
            }
            ui.horizontal_wrapped(|ui| {
                // a disk without any table has nothing to copy from: first the partitions have to be found
                let lost = scheme == "none" && !yes(&i["gpt"]["primary"]["present"]) && !yes(&i["gpt"]["backup"]["present"]);
                if !problems.is_empty() && !lost && ui::go(ui, "Wrench", t.tx("Analisar o reparo", "Analyze the repair"), idle).clicked() {
                    self.plan(&ctx, t.t("rescue.guard.gptTitle").into(), Repair::new(&target, &id, "gpt", &["restore-gpt", "--mode", disk::gpt_mode(&i)]));
                }
                let look = t.tx("Procurar partições perdidas", "Look for lost partitions");
                if (if lost { ui::go(ui, "Search", look, idle) } else { ui::act(ui, "Search", look, idle) }).clicked() {
                    self.guard = Guard::default();
                    let (a, on) = (self.args("scan-vbr", &[]), target.clone());
                    self.guard.job.start(&ctx, move || (String::new(), None, disk::stream("scan", &on, &a, |_| {})));
                }
                if ui::act(ui, "Save", t.tx("Fazer backup da tabela", "Back up the table"), idle && scheme != "none").clicked() {
                    (self.guard.saved, self.guard.error) = Default::default();
                    let (target, id) = (target.clone(), id.clone());
                    self.guard.job.start(&ctx, move || (String::new(), None, match disk::backup_path(&target, "tabela") {
                        Ok(out) => disk::engine(&["backup-table", &target, "--out", &out, &disk::id_arg(&id)]),
                        Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }),
                    }));
                }
                if ui::act(ui, "RotateCcw", t.t("rescue.guard.restore"), idle && !self.guard.ask.running()).clicked() {
                    let dir = disk::backup_dir(&target);
                    self.guard.ask.open(&ctx, move |d| d.set_directory(dir).add_filter("dhbk", &["dhbk"]).pick_file());
                }
            });
            self.guard_answer(ui, t);
        });
        if let Some(h) = self.guard.hits.clone() {
            ui::card(ui, |ui| {
                ui::section(ui, &format!("{} ({})", t.tx("Partições encontradas", "Partitions found"), h.len()));
                if self.guard.partial {
                    ui.label(RichText::new(t.tx("A busca foi cancelada antes do fim: pode haver outros volumes. Procure de novo até o fim para reconstruir a tabela.", "The search was cancelled before the end: there may be other volumes. Search again to the end to rebuild the table.")).color(P.warn));
                } else if h.is_empty() {
                    ui::help(ui, t.t("rescue.guard.noneFound"));
                }
                for v in &h {
                    ui.horizontal(|ui| {
                        ui::icon(ui, "HardDrive", 15.0, P.teal);
                        ui.label(format!("{} {}", s(&v["fs"]), s(&v["label"])));
                        ui.label(RichText::new(format!("{}  ·  LBA {}", size(t, &v["size"]), whole(t, n(&v["start_lba"])))).font(theme::mono(12.0)).color(P.muted));
                    });
                }
                if !h.is_empty() && ui::act(ui, "Wrench", t.t("rescue.guard.planMbr"), idle && !self.guard.partial).clicked() {
                    self.plan(&ctx, t.t("rescue.guard.mbrTitle").into(), Repair::new(&target, &id, "mbr", &["rebuild-mbr", "--volumes", &Value::from(h.clone()).to_string()]));
                }
            });
        }
        self.boot(ui, t, &i);
    }

    fn guard_answer(&self, ui: &mut Ui, t: &I18n) {
        if !self.guard.error.is_empty() {
            ui::notice(ui, P.bad, &error_text(t, &serde_json::from_str(&self.guard.error).unwrap_or_default()));
        }
        if !self.guard.saved.is_empty() {
            ui::notice(ui, P.ok, &format!("{} {}", t.t("rescue.guard.backupSaved"), self.guard.saved));
        }
    }

    /// How the disk starts a system.
    fn boot(&mut self, ui: &mut Ui, t: &I18n, i: &Value) {
        let ctx = ui.ctx().clone();
        let scheme = s(&i["scheme"]);
        let entries = arr(&i["mbr"]["entries"]);
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui::section(ui, t.tx("Inicialização", "Startup"));
            if !matches!(scheme, "gpt" | "mbr") {
                ui::help(ui, t.tx("Este disco não tem uma tabela de partições, então nenhum sistema inicia por ele. Para trazer as partições de volta, procure as perdidas aqui em cima.", "This disk has no partition table, so no system starts from it. To bring the partitions back, look for the lost ones above."));
            }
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
            if scheme == "mbr" && self.no_write().is_none() {
                ui.horizontal_wrapped(|ui| {
                    for e in entries.iter().filter(|e| s(&e["type"]) != "0xEE") {
                        let slot = n(&e["slot"]).to_string();
                        let title = format!("{} #{slot}", t.t("rescue.boot.setActive"));
                        if ui::act(ui, "Power", &title, !yes(&e["boot"]) && !self.guard.job.running()).clicked() {
                            let r = Repair::new(&self.target, &self.id(), "ativa", &["set-active", "--slot", &slot]);
                            self.plan(&ctx, title, r);
                        }
                    }
                });
            }
            ui::fold(t.tx("Recriar os arquivos de boot de um Windows desligado", "Create the boot files of an offline Windows again")).id_salt("offline").show(ui, |ui| {
                ui::help(ui, t.tx("O DarkHub ainda não muda o boot de um Windows desligado. Para recriar os arquivos de boot dele, use o Prompt de Comando como administrador e troque as letras pelas do seu caso:", "DarkHub does not change the boot of an offline Windows yet. To create its boot files again, use a Command Prompt as administrator and replace the letters with yours:"));
                let mut text = "bcdboot W:\\Windows /s S: /f UEFI      (GPT)\nbcdboot W:\\Windows /s W: /f BIOS      (MBR)\nbootsect /nt60 W: /mbr               (MBR)";
                let r = ui.add(egui::TextEdit::multiline(&mut text).font(theme::mono(12.0)).desired_width(f32::INFINITY));
                crate::name(&r, egui::Role::MultilineTextInput, t.t("rescue.boot.offline"));
            });
        });
    }

    fn show_review(&mut self, ctx: &egui::Context, t: &I18n) {
        let locked = self.no_write();
        let Some(r) = &mut self.review else { return };
        if let Some(v) = r.job.poll() {
            r.done = Some(v.unwrap_or_default());
        }
        let busy = r.job.running();
        let mut close = false;
        let writes = arr(&r.plan["writes"]);
        let m = ui::modal(ctx, egui::Id::unique("review")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 120.0).min(860.0));
            ui.spacing_mut().item_spacing.y = 8.0;
            let done = r.done.as_ref().is_some_and(|d| yes(&d["ok"]));
            ui.horizontal(|ui| {
                ui::glyph(ui, "Wrench", ui::here(ctx).tint, 40.0);
                ui.add_space(6.0);
                ui::lines(ui, &r.title, if done { "" } else { t.t("rescue.guard.sub") });
            });
            egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 380.0).max(160.0)).show(ui, |ui| {
                for x in arr(&r.plan["notes"]) {
                    ui.add(egui::Label::new(RichText::new(engine_text(t, s(x))).color(P.soft)).wrap());
                }
                if writes.is_empty() {
                    ui.label(RichText::new(t.t("rescue.guard.nothing")).color(P.ok));
                }
                for w in writes {
                    write_diff(ui, t, w);
                }
            });
            if !writes.is_empty() && let Some(no) = locked {
                ui.horizontal(|ui| {
                    ui::icon(ui, "Lock", 15.0, P.muted);
                    ui.label(RichText::new(no.text(t)).color(P.soft));
                });
            }
            if !writes.is_empty() && locked.is_none() && !done {
                ui::notice(ui, P.warn, t.tx("Com o plano errado, o disco pode ficar ilegível. Antes de gravar, o DarkHub guarda os setores atuais em um arquivo .dhbk: para voltar atrás, use \"Restaurar backup\" em Reparar tabela.", "With a wrong plan the disk may become unreadable. Before writing, DarkHub saves the current sectors to a .dhbk file: to go back, use \"Restore backup\" in Repair the table."));
                ui.add_enabled(!busy, ui::Check::new(&mut r.ack, t.t("rescue.guard.ack")));
                let number = disk::disk_number(&r.repair.target);
                if let Some(d) = number {
                    ask_number(ui, t, d, &mut r.typed, !busy);
                }
                let ready = r.ack && number.is_none_or(|d| r.typed.trim() == d.to_string());
                if ui::risk(ui, "Edit3", t.t("rescue.guard.apply"), ready && !busy).clicked() {
                    let (repair, typed, plan) = (r.repair.clone(), r.typed.clone(), r.plan.clone());
                    r.job.start(ctx, move || repair.apply(&typed, &plan));
                }
            }
            if busy {
                ui.horizontal(|ui| {
                    ui::spinner(ui);
                    ui.label(t.tx("Gravando. Não desligue o PC.", "Writing. Do not turn the PC off."));
                });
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

    fn sectors(&mut self, ui: &mut Ui, t: &I18n, write: bool) {
        let ctx = ui.ctx().clone();
        if self.editor.sector.is_none() && self.editor.error.is_empty() && !self.editor.job.running() && self.info.is_some() {
            self.read(&ctx, 0);
        }
        let mut go = None;
        let mut change = None;
        let locked = !write || self.no_write().is_some();
        let idle = !self.guard.job.running() && !self.editor.job.running() && !disk::busy();
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            let (at, total) = self.editor.sector.as_ref().map_or((0, 0), |v| (n(&v["lba"]) as i64, n(&v["total_sectors"]) as i64));
            // moving on would throw the edit away
            ui.add_enabled_ui(self.editor.edit.is_none(), |ui| ui.horizontal_wrapped(|ui| {
                let l = ui.label(t.tx("Setor", "Sector"));
                let r = ui.add(egui::TextEdit::singleline(&mut self.editor.lba).desired_width(120.0).font(theme::mono(12.5))).labelled_by(l.id);
                self.editor.lba.retain(|c| c.is_ascii_digit() || c == '-');
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui::button(ui, t.t("rescue.hex.go"), true).clicked() || enter {
                    go = self.editor.lba.parse().ok();
                }
                if ui.add_enabled_ui(at > 0, |ui| ui::icon_button(ui, "ChevronLeft", t.t("rescue.hex.prev"))).inner.clicked() {
                    go = Some(at - 1);
                }
                if ui.add_enabled_ui(at + 1 < total, |ui| ui::icon_button(ui, "ChevronRight", t.t("rescue.hex.next"))).inner.clicked() {
                    go = Some(at + 1);
                }
                ui.add_space(10.0);
                for (label, lba) in [(t.tx("Primeiro", "First"), 0), (t.tx("Cabeçalho GPT", "GPT header"), 1), (t.tx("Último", "Last"), -1)] {
                    if ui::button(ui, label, true).clicked() {
                        go = Some(lba);
                    }
                }
                if let Some(v) = &self.editor.sector {
                    ui::help(ui, &t.tx("de {n}", "of {n}").replace("{n}", &whole(t, n(&v["total_sectors"]))));
                }
            }));
            if !self.editor.error.is_empty() {
                ui::notice(ui, P.bad, &error_text(t, &serde_json::from_str(&self.editor.error).unwrap_or_default()));
            }
            let Some(v) = &self.editor.sector else {
                if self.editor.job.running() {
                    ui::skeleton(ui, vec2(ui.available_width(), 320.0));
                }
                return;
            };
            let raw = hex_bytes(s(&v["raw_hex"])).unwrap_or_default();
            if let Some(edit) = &mut self.editor.edit {
                let bytes = raw.len();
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
                    side(ui, now.as_deref().unwrap_or_default().chunks(16).map(|r| r.iter().map(|b| ascii(*b)).chain(['\n']).collect::<String>()).collect());
                });
                let ready = match &now {
                    None => Err(t.tx("Há algo que não é hexadecimal, ou um byte pela metade.", "Something here is not hexadecimal, or a byte is cut in half.").to_string()),
                    Some(b) if b.len() != bytes => Err(t.tx("O setor tem {n} bytes; aqui há {m}.", "The sector has {n} bytes; there are {m} here.").replace("{n}", &bytes.to_string()).replace("{m}", &b.len().to_string())),
                    Some(b) => Ok(b.iter().zip(&raw).filter(|(a, b)| a != b).count()),
                };
                match &ready {
                    Ok(c) => { ui::help(ui, &format!("{c} {}", t.t("rescue.guard.bytesChanged"))); }
                    Err(e) => { ui.label(RichText::new(e).color(P.warn)); }
                }
                let mut leave = false;
                ui.horizontal(|ui| {
                    if ui::go(ui, "Check", t.tx("Revisar antes de gravar", "Review before writing"), idle && !locked && ready.is_ok_and(|c| c > 0)).clicked() {
                        change = now.map(|b| (at, b.iter().map(|b| format!("{b:02x}")).collect::<String>()));
                    }
                    leave = ui::act(ui, "X", t.tx("Descartar a edição", "Discard the edit"), !self.guard.job.running()).clicked();
                });
                if leave {
                    self.editor.edit = None;
                }
                return;
            }
            ui.horizontal(|ui| {
                if write && ui::go(ui, "Edit3", t.tx("Editar este setor", "Edit this sector"), idle && !locked).clicked() {
                    self.guard.error.clear();
                    self.editor.edit = Some(raw.chunks(16).map(|r| r.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\n"));
                }
                if ui::act(ui, "Clipboard", t.tx("Copiar", "Copy"), true).clicked() {
                    ctx.copy_text(arr(&v["rows"]).iter().map(|r| format!("{:010X}  {}  {}\n", n(&r["offset"]), s(&r["hex"]), s(&r["ascii"]))).collect());
                }
                ui::help(ui, &sector_words(t, &v["decoded"]));
            });
            // what the bytes mean stands beside them where there is room
            let beside = if ui.available_width() > 860.0 { Layout::left_to_right(Align::Min) } else { Layout::top_down(Align::Min) };
            ui.with_layout(beside, |ui| {
                hex_table(ui, t, &raw, arr(&v["rows"]).first().map_or(0, |r| n(&r["offset"])));
                let rows = sector_facts(t, &v["decoded"]);
                if !rows.is_empty() {
                    ui.add_space(16.0);
                    ui.vertical(|ui| ui::facts(ui, "decoded", &rows));
                }
            });
        });
        if let Some(lba) = go {
            self.read(&ctx, lba);
        }
        if let Some((lba, hex)) = change {
            let r = Repair::new(&self.target, &self.id(), "setor", &["write-sector", "--lba", &lba.to_string(), "--hex", &hex]);
            self.plan(&ctx, format!("{} · LBA {lba}", t.tx("Gravar o setor editado", "Write the edited sector")), r);
        }
        self.guard_answer(ui, t);
    }

    // ---------------------------------------------------------------- recovery

    fn carve(&mut self, ui: &mut Ui, t: &I18n, d: &Drive) {
        let ctx = ui.ctx().clone();
        let running = self.carver.job.running();
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            let p = self.place(ui, t, d, t.tx("Onde procurar", "Where to look"));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui::section(ui, t.tx("O que procurar", "What to look for"));
                ui::tip(ui, t.t("rescue.carve.help"));
            });
            ui.add_enabled_ui(!running, |ui| self.types(ui, t));
            ui.add_space(4.0);
            ui::section(ui, t.tx("Onde guardar", "Where to keep them"));
            ui.horizontal(|ui| {
                if ui::act(ui, "FolderOpen", t.tx("Escolher a pasta", "Pick the folder"), !running && !self.carver.ask.running()).clicked() {
                    self.carver.ask.open(&ctx, |d| d.pick_folder());
                }
                match &self.carver.out {
                    Some(p) => ui.add(egui::Label::new(RichText::new(p.display().to_string()).font(theme::mono(12.0)).color(P.text)).truncate()),
                    None => ui::help(ui, t.tx("Em outro disco: gravar neste apagaria de vez o que você quer salvar.", "On another disk: writing to this one would erase for good what you want to save.")),
                };
            });
            ui.add_space(4.0);
            let ready = self.carver.out.is_some() && !self.carver.types.is_empty() && self.readable();
            if ui::go(ui, "LifeBuoy", t.tx("Procurar arquivos", "Look for files"), ready).clicked() {
                let out = self.carver.out.clone().unwrap_or_default().display().to_string();
                let types: Vec<&str> = self.carver.types.iter().copied().collect();
                let mut a = self.args("carve", &["--out", &out, "--types", &types.join(",")]);
                if let Some(p) = &p {
                    let sector = self.info.as_ref().map_or(512, |i| n(&i["sector_size"]).max(1));
                    a.extend(["--start-lba".into(), (p.offset / sector).to_string(), "--end-lba".into(), ((p.offset + p.size) / sector).to_string()]);
                }
                let on = self.target.clone();
                self.carver.on = on.clone();
                self.carver.went = self.carver.out.clone();
                self.carver.result = None;
                self.carver.found = Default::default();
                let list = self.carver.found.clone();
                self.carver.job.start(&ctx, move || disk::stream("carve", &on, &a, move |v| {
                    let mut l = list.lock().unwrap_or_else(|e| e.into_inner());
                    // the files are all on disk; the list on screen stops here
                    if l.len() < 2000 {
                        l.push(v["file"].clone());
                    }
                }));
            }
        });
        if self.carver.on != self.target {
            return; // the files are of another disk
        }
        let list = self.carver.found.lock().unwrap_or_else(|e| e.into_inner());
        if list.is_empty() && self.carver.result.is_none() {
            return;
        }
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            if let Some(v) = &self.carver.result {
                let ok = yes(&v["ok"]) && !yes(&v["cancelled"]);
                ui.horizontal(|ui| {
                    ui::at_right(ui, |ui| {
                        if let Some(d) = self.carver.went.as_ref().filter(|_| !list.is_empty()) && ui::act(ui, "FolderOpen", t.tx("Abrir a pasta", "Open the folder"), true).clicked() {
                            sys::open_path(d);
                        }
                    });
                    ui::icon(ui, if ok { "CheckCircle" } else { "AlertTriangle" }, 18.0, if ok { P.ok } else { P.warn });
                    ui.add(egui::Label::new(RichText::new(carve_text(t, v)).font(theme::semibold(14.0)).color(P.strong)).wrap());
                });
            }
            egui::ScrollArea::vertical().max_height(360.0).show_rows(ui, 34.0, list.len(), |ui, range| {
                for i in range {
                    let f = &list[i];
                    let name = file_name(s(&f["path"]));
                    let broken = if yes(&f["damaged"]) { t.tx("com setores ilegíveis", "with unreadable sectors") } else { "" };
                    let r = ui::row(ui, i, &name, false, 34.0, |ui| {
                        ui::at_right(ui, |ui| {
                            ui.label(RichText::new(size(t, &f["size"])).font(theme::mono(12.0)).color(P.soft));
                            if !broken.is_empty() {
                                ui::badge(ui, broken, P.warn);
                            }
                        });
                        ui::icon(ui, family(s(&f["type"])), 16.0, P.teal);
                        ui.add_space(4.0);
                        ui::lines(ui, &name, "");
                    });
                    if r.on_hover_text(t.tx("Mostrar na pasta", "Show in the folder")).clicked() {
                        sys::show_in_folder(Path::new(s(&f["path"])));
                    }
                }
            });
        });
    }
    /// Kinds of files, by family; the single types are one click away.
    fn types(&mut self, ui: &mut Ui, t: &I18n) {
        let l = [("FileImage", t.tx("Fotos", "Photos")), ("Video", t.tx("Vídeos e gravações", "Videos and recordings")), ("FileText", t.tx("Documentos", "Documents")), ("FileArchive", t.tx("Pacotes e dados", "Archives and data"))];
        disk_map::cells(ui, 200.0, l.len(), |ui, i| {
            let (icon, name) = l[i];
            let mine: Vec<&'static str> = CARVE_TYPES.into_iter().filter(|k| family(k) == icon).collect();
            let on = mine.iter().filter(|k| self.carver.types.contains(*k)).count();
            let types = mine.join(", ").to_uppercase();
            let r = ui::row(ui, icon, &format!("{name}: {types}"), on > 0, 52.0, |ui| {
                ui::at_right(ui, |ui| {
                    let r = ui::icon(ui, if on == mine.len() { "CheckSquare" } else { "Square" }, 16.0, if on > 0 { P.corona } else { P.muted }).rect;
                    if (1..mine.len()).contains(&on) {
                        ui.painter().rect_filled(Rect::from_center_size(r.center(), vec2(8.0, 2.0)), 1.0, P.corona);
                    }
                });
                ui::icon(ui, icon, 20.0, if on > 0 { P.teal } else { P.muted });
                ui.add_space(6.0);
                ui::lines(ui, name, &types);
            });
            if r.clicked() {
                for k in mine {
                    if on > 0 { self.carver.types.remove(k); } else { self.carver.types.insert(k); }
                }
            }
        });
        ui::fold(t.tx("Escolher tipo por tipo", "Choose type by type")).id_salt("types").show(ui, |ui| ui.horizontal_wrapped(|ui| {
            for k in CARVE_TYPES {
                let mut on = self.carver.types.contains(k);
                if ui::check(ui, &mut on, k.to_uppercase()).changed() {
                    if on { self.carver.types.insert(k); } else { self.carver.types.remove(k); }
                }
                ui.add_space(6.0);
            }
        }));
    }

    // ---------------------------------------------------------------- copies

    fn collect_copy(&mut self, ctx: &egui::Context, t: &I18n) {
        if let Some(r) = self.cloner.job.poll() {
            let v = r.unwrap_or_default();
            let c = &mut self.cloner;
            let folder = c.form.to_image.then(|| Path::new(&c.form.target).parent().map(Path::to_path_buf)).flatten();
            let (view, on, text) = (c.view, c.form.target.clone(), copy_text(t, c.view, &v).0);
            // the target has other partitions now
            (c.checked, c.source, c.target, c.looked) = Default::default();
            self.end(view, on, &v, folder, text);
            self.cloner.result = Some(v);
            self.reload(ctx);
        }
        let c = &mut self.cloner;
        if let Some(r) = c.checking.poll() {
            c.checked = current(&c.form, r);
            c.typed.clear();
        }
        if let Some(Ok((source, target, v))) = c.look.poll() {
            let (slot, now) = if source { (&mut c.source, &c.form.source) } else { (&mut c.target, &c.form.target) };
            if target == *now {
                *slot = Some(v);
            }
        }
        if let Some(p) = c.ask.poll() {
            *(if c.view == View::Image { &mut c.form.target } else { &mut c.form.source }) = p.display().to_string();
            (c.checked, c.result) = (None, None);
        }
    }

    fn copy(&mut self, ui: &mut Ui, t: &I18n, cards: &[Drive], v: View) {
        let ctx = ui.ctx().clone();
        let busy = self.cloner.job.running();
        let list = self.drives.clone().unwrap_or_default();
        let real = |target: &str| cards.iter().find(|d| d.table != IMAGE && self.target_of(d) == target);
        if self.cloner.view != v {
            if busy {
                ui::help(ui, t.tx("Há outra cópia em andamento. Espere ela terminar, ou cancele.", "Another copy is going on. Wait for it to end, or cancel it."));
                return;
            }
            // it begins from the disk on screen, or goes to it
            let mut form = Copy { to_image: v == View::Image, verify: true, ..Default::default() };
            match v {
                View::Restore => {
                    form.source = self.image.clone();
                    form.target = real(&self.target).filter(|d| no_erase(Some(&list), &self.target, d).is_none()).map_or(String::new(), |_| self.target.clone());
                }
                _ => form.source = real(&self.target).map_or(String::new(), |_| self.target.clone()),
            }
            self.cloner = Cloner { view: v, form, ..Default::default() };
        }
        let c = &mut self.cloner;
        let before = c.form.clone();
        // which of the two sides is a disk; the other one is a file
        let (from_disk, to_disk) = (v != View::Restore, v != View::Image);
        let disks: Vec<Drive> = cards.iter().filter(|d| d.table != IMAGE).cloned().collect();
        let of = |d: &Drive| format!("disk:{}", d.number);
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.add_enabled_ui(!busy, |ui| {
                let was = c.part;
                ui::tabs(ui, &mut c.part, &[(false, t.t("rescue.surface.whole")), (true, t.tx("Só uma partição", "Only a partition"))]);
                if was != c.part {
                    (c.from, c.to) = (None, None);
                }
                let wide = (ui.available_width() - 34.0) / 2.0 - ui.spacing().item_spacing.x;
                ui.horizontal_top(|ui| {
                    for source in [true, false] {
                        if !source {
                            ui.vertical(|ui| {
                                // beside the cards, under the names
                                ui.add_space(ui.spacing().interact_size.y + ui.spacing().item_spacing.y);
                                disk_map::arrow(ui, 64.0);
                            });
                        }
                        ui.allocate_ui_with_layout(vec2(wide, 90.0), Layout::top_down(Align::Min), |ui| {
                            ui.set_width(wide);
                            let is_disk = if source { from_disk } else { to_disk };
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(if source { t.tx("Copiar de", "Copy from") } else { t.tx("Copiar para", "Copy to") }).font(theme::medium(12.5)).color(P.soft));
                                if !source && is_disk && c.result.is_none() {
                                    ui::badge(ui, t.tx("Será apagado", "Will be erased"), P.warn);
                                }
                            });
                            let (value, other) = if source { (&mut c.form.source, c.form.target.clone()) } else { (&mut c.form.target, c.form.source.clone()) };
                            if !is_disk {
                                let name = if value.is_empty() { if source { t.tx("Escolher o arquivo", "Choose the file").to_string() } else { t.tx("Escolher onde salvar", "Choose where to save it").to_string() } } else { file_name(value) };
                                let line = if value.is_empty() { t.tx("img, raw, dd, bin ou iso", "img, raw, dd, bin or iso").to_string() } else { value.clone() };
                                if slab(ui, vec2(wide, 64.0), &name, &line, egui::Role::Button, |ui, r, hot| ui::glyph_at(ui, "Disc", P.teal, r, hot)).clicked() {
                                    let (kind, new) = (t.t("rescue.clone.srcImage").to_string(), t.tx("disco.img", "disk.img").to_string());
                                    c.ask.open(&ctx, move |d| if source { image_filter(d, &kind).pick_file() } else { d.set_file_name(new).add_filter("img", &["img"]).save_file() });
                                }
                                return;
                            }
                            let now = disks.iter().position(|d| of(d) == *value);
                            let why = |d: &Drive| if source { None } else { no_erase(Some(&list), &of(d), d) };
                            if let Some(i) = chooser(ui, t, if source { "source" } else { "target" }, &disks, now, vec2(wide, 64.0), why).filter(|i| of(&disks[*i]) != other) {
                                *value = of(&disks[i]);
                            }
                            let (look, at) = if source { (&c.source, &mut c.from) } else { (&c.target, &mut c.to) };
                            if c.part && let Some(d) = now.map(|i| &disks[i]) {
                                let l = if d.table.is_empty() { look.as_ref().map(disk_map::of_engine).unwrap_or_default() } else { disk_map::pieces(&d.parts, d.size.unwrap_or(0)) };
                                let l: Vec<Piece> = l.into_iter().filter(|p| p.part.is_some()).collect();
                                ui::help(ui, t.t("rescue.clone.choosePart"));
                                if let Some(x) = ui.push_id(source, |ui| disk_map::map(ui, t, &l, *at, true)).inner {
                                    *at = Some(x);
                                }
                            }
                        });
                    }
                });
                if c.result.is_none() {
                    ui::check(ui, &mut c.form.verify, t.tx("Conferir a cópia no fim (SHA-256)", "Check the copy at the end (SHA-256)"));
                }
            });
            if c.form.source != before.source {
                (c.from, c.source) = (None, None);
                c.looked.0.clear();
            }
            if c.form.target != before.target {
                (c.to, c.target) = (None, None);
                c.looked.1.clear();
            }
            c.form.source_part = if c.part { slot(c.source.as_ref(), c.from) } else { None };
            c.form.target_part = if c.part { slot(c.target.as_ref(), c.to) } else { None };
            if c.form != before {
                (c.checked, c.result) = (None, None);
            }
            // what is on the two disks, one at a time
            if !c.look.running() && !list.is_null() {
                let mut look = |source: bool, target: &str, seen: &mut String| {
                    if disk::disk_number(target).is_none() || seen == target {
                        return false;
                    }
                    *seen = target.into();
                    let (target, id) = (target.to_string(), disk::identity(&list, target));
                    c.look.start(&ctx, move || {
                        let v = disk::engine(&["inspect", &target, &disk::id_arg(&id)]);
                        (source, target, v)
                    });
                    true
                };
                let _ = look(true, &c.form.source, &mut c.looked.0) || look(false, &c.form.target, &mut c.looked.1);
            }
            for v in [&c.source, &c.target].into_iter().flatten().filter(|v| !yes(&v["ok"])) {
                ui::notice(ui, P.bad, &error_text(t, v));
            }
            if busy {
                ui::help(ui, t.tx("Copiando. Não desligue o PC nem desconecte os discos.", "Copying. Do not turn the PC off or disconnect the disks."));
                return;
            }
            if let Some(v) = &c.result {
                let (text, state) = copy_text(t, c.view, v);
                ui::notice(ui, state.color(), &text);
                for x in arr(&v["gpt_resized"]) {
                    ui::help(ui, &engine_text(t, s(x)));
                }
                if c.view == View::Clone && !c.part && yes(&v["ok"]) && !yes(&v["cancelled"]) {
                    ui::help(ui, t.tx("Com os dois discos ligados, o Windows pode deixar a cópia offline, porque os dois têm a mesma identidade. Ela aparece quando o original for desconectado.", "With both disks connected, Windows may keep the copy offline, because both have the same identity. It shows up when the original is disconnected."));
                }
                if !s(&v["source_sha256"]).is_empty() {
                    ui.label(RichText::new(format!("SHA-256 {}", s(&v["source_sha256"]))).font(theme::mono(11.0)).color(P.muted));
                }
                ui.horizontal(|ui| {
                    if c.form.to_image && yes(&v["ok"]) && ui::act(ui, "FolderOpen", t.tx("Mostrar na pasta", "Show in the folder"), true).clicked() {
                        sys::show_in_folder(Path::new(&c.form.target));
                    }
                    if ui::act(ui, "RotateCcw", t.tx("Fazer outra cópia", "Make another copy"), true).clicked() {
                        c.view = View::Home; // begins again
                    }
                });
                return;
            }
            let chosen = !c.form.source.is_empty() && !c.form.target.is_empty() && (!c.part || (!from_disk || c.form.source_part.is_some()) && (!to_disk || c.form.target_part.is_some()));
            if !chosen {
                return;
            }
            // looking writes nothing, so nobody has to ask for it
            if c.checked.is_none() {
                if !c.checking.running() && !disk::busy() {
                    let f = Copy { source_id: disk::identity(&list, &c.form.source), target_id: disk::identity(&list, &c.form.target), ..c.form.clone() };
                    c.checking.start(&ctx, move || {
                        let v = f.check();
                        (f, v)
                    });
                }
                ui.horizontal(|ui| {
                    ui::spinner(ui);
                    ui::help(ui, if c.checking.running() { t.tx("Conferindo se cabe...", "Checking if it fits...") } else { t.tx("Esperando o trabalho acima terminar...", "Waiting for the work above to end...") });
                });
                return;
            }
            let Some((form, v)) = c.checked.clone() else { return };
            if !yes(&v["ok"]) {
                ui::notice(ui, P.bad, &error_text(t, &v));
                if ui::act(ui, "RefreshCw", t.tx("Tentar de novo", "Try again"), true).clicked() {
                    c.checked = None;
                }
                return;
            }
            ui.label(format!("{} {}{}.", t.t("rescue.clone.willCopy"), size(t, &v["bytes"]), if v["target_bytes"].is_number() { format!(" {} {}", t.t("rescue.clone.into"), size(t, &v["target_bytes"])) } else { String::new() }));
            if disks.iter().any(|d| of(d) == form.source && d.windows()) {
                ui::notice(ui, P.warn, t.tx("O Windows em uso está neste disco e continua gravando nele durante a cópia. Feche os programas antes: um arquivo que muda no meio pode sair estragado na cópia.", "The Windows in use is on this disk and goes on writing to it during the copy. Close your programs first: a file that changes halfway may come out broken in the copy."));
            }
            if form.to_image {
                if ui::go(ui, "Disc", t.t("rescue.clone.startImage"), true).clicked() {
                    c.job.start(&ctx, move || form.run("", &v));
                }
                return;
            }
            let Some(d) = disks.iter().find(|d| of(d) == form.target) else { return };
            // it could be written to when it was chosen; the engine asks the same again before the first byte
            if let Some(no) = no_erase(Some(&list), &form.target, d) {
                ui::notice(ui, P.warn, no.text(t));
                return;
            }
            let piece = c.to.filter(|_| c.part).and_then(|at| disk_map::pieces(&d.parts, d.size.unwrap_or(0)).into_iter().find(|p| p.offset == at));
            let who = format!("{}  ·  {}", d.model, disk_map::line(t, d));
            ui::notice(ui, P.warn, &match piece {
                _ if !c.part => format!("{}\n{who}", t.t("rescue.clone.erase")),
                p => format!("{}\n{}, {who}", t.tx("Tudo nesta partição será apagado e substituído. As outras partições do disco não mudam, mas são desmontadas durante a cópia.", "Everything on this partition will be erased and replaced. The other partitions of the disk do not change, but are dismounted during the copy."), p.map(|p| disk_map::title(t, &p)).unwrap_or_default()),
            });
            ask_number(ui, t, d.number, &mut c.typed, true);
            let text = if c.view == View::Restore { t.tx("Apagar e restaurar", "Erase and restore") } else { t.tx("Apagar e clonar", "Erase and clone") };
            if ui::risk(ui, c.view.about(t).0, text, c.typed.trim() == d.number.to_string()).clicked() {
                let typed = c.typed.clone();
                c.job.start(&ctx, move || form.run(&typed, &v));
            }
        });
    }
}

// -------------------------------------------------------------------- what the engine answered, in a sentence

fn surface_text(t: &I18n, v: &Value, what: &str) -> (String, State) {
    if !yes(&v["ok"]) {
        return (error_text(t, v), State::Failing);
    }
    let (bad, slow) = (n(&v["bad"]), n(&v["slow"]) + n(&v["very_slow"]));
    let mut o = if bad > 0 { count(t, bad, t.tx("1 área que não pôde ser lida", "1 area that could not be read"), t.tx("{n} áreas que não puderam ser lidas", "{n} areas that could not be read")) } else { t.tx("Nenhum defeito", "No defect").into() };
    if yes(&v["complete"]) && !what.is_empty() {
        o += &t.tx(" em {x}", " in {x}").replace("{x}", what);
    }
    o += ". ";
    if slow > 0 {
        o += &count(t, slow, t.tx("1 área lenta.", "1 slow area."), t.tx("{n} áreas lentas.", "{n} slow areas."));
    }
    if !yes(&v["complete"]) {
        o += t.tx(" O teste parou antes do fim.", " The test stopped before the end.");
    }
    (o.replace("  ", " ").trim().into(), if bad > 0 { State::Failing } else if slow > 0 || !yes(&v["complete"]) { State::Attention } else { State::Healthy })
}

fn carve_text(t: &I18n, v: &Value) -> String {
    if !yes(&v["ok"]) {
        return error_text(t, v);
    }
    let mut o = match n(&v["total_files"]) {
        0 => t.tx("Nenhum arquivo encontrado", "No file found").to_string(),
        f => format!("{}  ·  {}", count(t, f, t.tx("1 arquivo recuperado", "1 file recovered"), t.tx("{n} arquivos recuperados", "{n} files recovered")), size(t, &v["total_bytes"])),
    };
    if n(&v["bad_sectors"]) > 0 {
        o += &format!("  ·  {} {}", whole(t, n(&v["bad_sectors"])), t.t("rescue.badSectors"));
    }
    if yes(&v["cancelled"]) {
        o += t.tx("  ·  a busca parou antes do fim", "  ·  the search stopped before the end");
    }
    o
}

fn copy_text(t: &I18n, view: View, v: &Value) -> (String, State) {
    if !yes(&v["ok"]) {
        let mut text = error_text(t, v);
        if matches!(s(&v["code"]), "device_gone" | "io_error" | "disk_full") {
            text += &format!("\n{}", t.tx("O destino pode ter ficado incompleto: não use essa cópia.", "The target may be incomplete: do not use this copy."));
        }
        return (text, State::Failing);
    }
    if yes(&v["cancelled"]) {
        return (t.t("rescue.clone.cancelled").into(), State::Attention);
    }
    if v["verified"] == false {
        return (t.t("rescue.clone.verifyFailed").into(), State::Failing);
    }
    let bad = n(&v["bad_sectors"]);
    if bad > 0 {
        return (format!("{}\n{} {} {}", t.tx("A cópia terminou, mas parte da origem não pôde ser lida. Esses trechos estão vazios no destino, e arquivos que passam por eles podem não abrir.", "The copy ended, but part of the source could not be read. Those parts are empty on the target, and files that go through them may not open."), whole(t, bad), t.t("rescue.badSectors"), t.t("rescue.clone.zeroed")), State::Attention);
    }
    let what = match view {
        View::Image => t.tx("Imagem criada", "Image created"),
        View::Restore => t.tx("Imagem restaurada", "Image restored"),
        _ => t.tx("Cópia pronta", "The copy is ready"),
    };
    let time = v["seconds"].as_f64().map(|x| t.tx(" em {x}", " in {x}").replace("{x}", &took(t, x as u64))).unwrap_or_default();
    let checked = if yes(&v["verified"]) { t.tx(" Conferida: é idêntica à origem.", " Checked: it is identical to the source.") } else { "" };
    (format!("{what}: {}{time}.{checked}", size(t, &v["bytes"])), State::Healthy)
}

/// What a sector is.
fn sector_words(t: &I18n, d: &Value) -> String {
    if d["gpt_header"].is_object() {
        return format!("{}  ·  {}", t.t("rescue.hex.gpt"), t.t(if yes(&d["gpt_header"]["crc_ok"]) { "rescue.hex.crcOk" } else { "rescue.hex.crcBad" }));
    }
    if d["vbr"].is_object() {
        return format!("{}  ·  {} {}", t.t("rescue.hex.vbr"), s(&d["vbr"]["fs"]), s(&d["vbr"]["label"]));
    }
    if !arr(&d["mbr_entries"]).is_empty() {
        return t.t("rescue.hex.mbrTable").into();
    }
    if yes(&d["signature_55aa"]) { format!("{}: {}", t.t("rescue.hex.sig"), t.t("rescue.yes")) } else { t.t("rescue.hex.plain").into() }
}
fn sector_facts(t: &I18n, d: &Value) -> Vec<(String, String)> {
    let mut rows = vec![];
    if d["vbr"].is_object() {
        rows.push((t.t("rescue.size").into(), format!("{} {}", whole(t, n(&d["vbr"]["sectors"])), t.t("rescue.sectors"))));
    }
    let g = &d["gpt_header"];
    if g.is_object() {
        rows.push((t.tx("Este cabeçalho", "This header").into(), format!("LBA {}", whole(t, n(&g["my_lba"])))));
        rows.push((t.tx("A outra cópia", "The other copy").into(), format!("LBA {}", whole(t, n(&g["alternate_lba"])))));
        rows.push((t.t("rescue.hex.entries").into(), format!("{}, LBA {}", n(&g["num_entries"]), n(&g["entries_lba"]))));
        rows.push(("GUID".into(), s(&g["disk_guid"]).into()));
    }
    for e in arr(&d["mbr_entries"]) {
        rows.push((format!("{} #{}", t.t("rescue.hex.mbrTable"), n(&e["slot"])), format!("{} {} · LBA {} · {} {}", s(&e["type"]), engine_text(t, s(&e["type_name"])), whole(t, n(&e["lba_start"])), whole(t, n(&e["sectors"])), t.t("rescue.sectors"))));
    }
    rows
}

/// What the makers mean by the numbers of the SMART table.
fn counter(t: &I18n, id: u8) -> &'static str {
    match id {
        1 => t.tx("Erros de leitura", "Read errors"),
        3 => t.tx("Tempo para girar", "Time to spin up"),
        4 => t.tx("Partidas do motor", "Motor starts"),
        5 => t.tx("Setores trocados", "Replaced sectors"),
        7 => t.tx("Erros de posição da cabeça", "Seek errors"),
        9 => t.tx("Horas ligado", "Hours on"),
        10 => t.tx("Tentativas de girar", "Spin retries"),
        12 => t.tx("Vezes ligado", "Times turned on"),
        173 | 177 | 233 => t.tx("Desgaste da memória", "Wear of the memory"),
        174 | 192 => t.tx("Desligamentos sem aviso", "Power cuts"),
        184 => t.tx("Erros por dentro do disco", "Errors inside the drive"),
        187 => t.tx("Erros sem conserto", "Errors without repair"),
        188 => t.tx("Comandos sem resposta", "Commands without an answer"),
        190 | 194 => t.tx("Temperatura", "Temperature"),
        193 => t.tx("Vezes que a cabeça recolheu", "Times the head was parked"),
        196 => t.tx("Trocas de setores", "Sector replacements"),
        197 => t.tx("Setores difíceis de ler", "Sectors hard to read"),
        198 => t.tx("Setores perdidos", "Lost sectors"),
        199 => t.tx("Erros no cabo", "Cable errors"),
        231 => t.tx("Vida restante", "Life left"),
        232 => t.tx("Reserva disponível", "Spare left"),
        241 => t.tx("Total gravado", "Total written"),
        242 => t.tx("Total lido", "Total read"),
        _ => t.tx("Contador do fabricante", "Counter of the maker"),
    }
}
/// Icon of the family of a kind of file.
fn family(kind: &str) -> &'static str {
    match kind {
        "jpg" | "png" | "gif" | "bmp" | "heic" | "avif" => "FileImage",
        "mp4" | "mov" | "3gp" | "m4a" => "Video",
        "pdf" | "docx" | "xlsx" | "pptx" => "FileText",
        _ => "FileArchive",
    }
}


// -------------------------------------------------------------------- pieces of the page

fn line(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, P.line);
}
/// The name of a group of tools.
fn group(ui: &mut Ui, icon: &'static str, text: &str) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui::icon(ui, icon, 13.0, P.muted);
        ui.label(RichText::new(text).font(theme::medium(12.5)).color(P.soft));
    });
}

const TOOL: f32 = 104.0;
const TOOL_WIDE: f32 = 180.0;
/// A tool to open. `off`: why it does not work on the disk of the screen.
fn tool(ui: &mut Ui, t: &I18n, v: View, ready: bool, off: Option<&str>) -> Response {
    let (icon, name, line) = v.about(t);
    let line = off.unwrap_or(line);
    let mark = match v {
        _ if off.is_some() => "",
        View::Clone => t.tx("Apaga o destino", "Erases the target"),
        View::Restore => t.tx("Apaga o disco", "Erases the disk"),
        _ => "",
    };
    motion::staged(ui, |ui| {
        let on = ready && off.is_none();
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), TOOL), if on { Sense::click() } else { Sense::hover() });
        resp.widget_info(|| WidgetInfo::labeled(egui::Role::Button, on, format!("{name}. {line} {mark}")));
        if !ui.is_rect_visible(r) {
            return resp;
        }
        let tint = if on { ui::here(ui.ctx()).tint } else { P.faint };
        let hot = if on {
            ui::surface(ui, r, &resp, tint, false)
        } else {
            ui.painter().add(ui::plate(r, P.card.gamma_multiply(0.5), P.line));
            0.0
        };
        ui::glyph_at(ui, icon, tint, Rect::from_min_size(r.min + vec2(14.0, 11.0), Vec2::splat(34.0)), hot);
        if !mark.is_empty() {
            let g = ui::text_in(ui, mark, theme::medium(10.5), P.soft, 110.0, 1);
            let at = Rect::from_min_size(pos2(r.right() - g.size().x - 30.0, r.top() + 13.0), g.size() + vec2(12.0, 5.0));
            ui.painter().rect_filled(at, 6.0, P.line);
            ui.painter().galley(at.min + vec2(6.0, 2.5), g, P.soft);
        }
        let wide = r.width() - 28.0;
        let g = ui::text_in(ui, name, theme::semibold(13.5), if on { P.strong } else { P.soft }, wide, 1);
        ui.painter().galley(pos2(r.left() + 14.0, r.top() + 50.0), g, P.strong);
        let g = ui::text_in(ui, line, FontId::proportional(11.5), P.muted, wide, 2);
        ui.painter().galley(pos2(r.left() + 14.0, r.top() + 68.0), g, P.muted);
        resp
    })
}

/// A card with a name and a line, where something was or will be chosen.
fn slab(ui: &mut Ui, size: Vec2, name: &str, line: &str, role: egui::Role, lead: impl FnOnce(&mut Ui, Rect, f32)) -> Response {
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    let on = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::labeled(role, on, format!("{name}. {line}")));
    let hot = ui::surface(ui, r, &resp, P.teal, false);
    let g = Rect::from_center_size(pos2(r.left() + 32.0, r.center().y), Vec2::splat(36.0));
    lead(ui, g, hot);
    let (x, wide) = (g.right() + 12.0, r.right() - g.right() - 42.0);
    let a = ui::text_in(ui, name, theme::semibold(13.5), P.strong, wide, 1);
    let b = ui::text_in(ui, line, FontId::proportional(12.0), P.muted, wide, 1);
    let top = r.center().y - (a.size().y + b.size().y + 2.0) / 2.0;
    let y = top + a.size().y + 2.0;
    ui.painter().galley(pos2(x, top), a, P.strong);
    ui.painter().galley(pos2(x, y), b, P.muted);
    if role == egui::Role::ComboBox {
        ui::chevron(ui, pos2(r.right() - 20.0, r.center().y), 1.0, P.soft.lerp_to_gamma(P.strong, hot));
    }
    resp
}
/// The disk that something works on, with the list of all of them behind it. `no`: why one cannot be chosen; it stays in sight.
fn chooser(ui: &mut Ui, t: &I18n, id: &str, cards: &[Drive], now: Option<usize>, size: Vec2, no: impl Fn(&Drive) -> Option<No>) -> Option<usize> {
    let d = now.map(|i| &cards[i]);
    let (name, line) = d.map_or((t.tx("Escolher o disco", "Choose the disk").into(), t.tx("Clique para ver a lista", "Click to see the list").into()), |d| (d.model.clone(), disk_map::line(t, d)));
    let resp = ui.push_id(id, |ui| slab(ui, size, &name, &line, egui::Role::ComboBox, |ui, r, hot| match d {
        Some(d) => ui::glyph_at(ui, if d.table == IMAGE { "Disc" } else { "HardDrive" }, d.state().0.color(), r, hot),
        None => ui::glyph_at(ui, "HardDrive", P.teal, r, hot),
    })).inner;
    let mut pick = None;
    // a click on one that cannot be chosen leaves the list there
    egui::Popup::menu(&resp).width(size.x.max(360.0)).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.set_width(size.x.max(360.0));
        for (i, d) in cards.iter().enumerate() {
            let why = no(d);
            let line = why.map_or_else(|| disk_map::line(t, d), |w| w.short(t).into());
            let r = ui.add_enabled_ui(why.is_none(), |ui| ui::row(ui, i, &format!("{}. {line}", d.model), now == Some(i), 52.0, |ui| {
                if why.is_some() {
                    ui::at_right(ui, |ui| ui::icon(ui, "Lock", 14.0, P.muted));
                }
                ui::glyph(ui, if d.table == IMAGE { "Disc" } else { "HardDrive" }, d.state().0.color(), 34.0);
                ui.add_space(6.0);
                ui::lines(ui, &d.model, &line);
            })).inner;
            if r.clicked() {
                pick = Some(i);
                ui.close();
            }
        }
    });
    pick
}

/// One line that stays above everything else of the page. `link`: its name and colour, when a click on it goes somewhere.
fn strip(ui: &mut Ui, id: &str, link: Option<(&str, Color32)>, add: impl FnOnce(&mut Ui)) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), if link.is_some() { Sense::click() } else { Sense::hover() });
    if let Some((name, tint)) = link {
        resp.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, name));
        ui::surface(ui, r, &resp, tint, true);
    } else {
        ui.painter().add(ui::plate(r, P.raised, P.line_strong));
    }
    add(&mut ui.new_child(UiBuilder::new().id_salt(id).max_rect(r.shrink2(vec2(16.0, 6.0))).layout(Layout::left_to_right(Align::Center))));
    ui.add_space(4.0);
    resp
}
/// Something that happened, until it is closed. True: close it.
fn closing(ui: &mut Ui, t: &I18n, tint: Color32, icon: &'static str, text: &str) -> bool {
    let mut close = false;
    strip(ui, text, None, |ui| {
        close = ui::at_right(ui, |ui| ui::icon_button(ui, "X", t.t("rescue.close")).clicked());
        ui::icon(ui, icon, 18.0, tint);
        ui.add_space(4.0);
        ui::lines(ui, text, "");
    });
    close
}
fn ask_number(ui: &mut Ui, t: &I18n, number: u32, typed: &mut String, enabled: bool) {
    ui.horizontal(|ui| {
        let l = ui.label(format!("{} ({number})", t.t("rescue.guard.type")));
        ui.add_enabled(enabled, egui::TextEdit::singleline(typed).desired_width(70.0)).labelled_by(l.id);
    });
}

/// One square for each stretch of the disk. `tested`: the share already read; the rest is empty.
fn blocks(ui: &mut Ui, t: &I18n, map: &str, tested: f64) {
    const COLS: usize = 60;
    let colors = [(P.ok.gamma_multiply(0.45), t.tx("Rápido", "Fast")), (P.warn.gamma_multiply(0.5), t.tx("Lento", "Slow")), (P.warn, t.tx("Muito lento", "Very slow")), (P.bad, t.tx("Com defeito", "Broken")), (P.line, t.tx("Ainda não lido", "Not read yet"))];
    let count = if map.is_empty() { COLS * 10 } else { map.len() };
    let w = ui.available_width() / COLS as f32;
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), count.div_ceil(COLS) as f32 * 15.0), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(egui::Role::Image, true, t.t("rescue.surface.map")));
    let read = (tested * count as f64) as usize;
    for i in 0..count {
        let min = r.min + vec2((i % COLS) as f32 * w, (i / COLS) as f32 * 15.0);
        let kind = map.as_bytes().get(i).filter(|_| i < read).map_or(4, |c| usize::from(c.saturating_sub(b'0')).min(3));
        ui.painter().rect_filled(Rect::from_min_size(min, vec2(w - 2.0, 13.0)), 2.5, colors[kind].0);
    }
    ui.horizontal(|ui| {
        for (c, name) in colors {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(9.0), Sense::hover());
            ui.painter().rect_filled(r, 2.5, c);
            ui.label(RichText::new(name).size(11.5).color(P.muted));
            ui.add_space(6.0);
        }
    });
}

fn ascii(b: u8) -> char {
    if (0x20..0x7f).contains(&b) { b as char } else { '.' }
}
/// The bytes of a sector: zeros fade, the signature shines, and a byte under the mouse says its value.
fn hex_table(ui: &mut Ui, t: &I18n, b: &[u8], start: u64) {
    let font = theme::mono(12.0);
    let mut job = egui::text::LayoutJob::default();
    let mut add = |s: &str, c: Color32| job.append(s, 0.0, egui::TextFormat::simple(font.clone(), c));
    for (r, row) in b.chunks(16).enumerate() {
        add(&format!("{:010X}  ", start + r as u64 * 16), P.muted);
        for (i, v) in row.iter().enumerate() {
            let at = r * 16 + i;
            let mark = (at == 510 && *v == 0x55) || (at == 511 && *v == 0xAA && b[510] == 0x55);
            add(&format!("{v:02X} "), if mark { P.corona } else if *v == 0 { P.faint } else { P.text });
        }
        add(&format!(" {}\n", row.iter().map(|v| ascii(*v)).collect::<String>()), P.soft);
    }
    let g = ui.painter().layout_job(job);
    let (r, resp) = ui.allocate_exact_size(g.size(), Sense::hover());
    crate::name(&resp, egui::Role::Label, "Hex");
    let tall = g.size().y / (b.len().div_ceil(16) + 1).max(1) as f32;
    let wide = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
    ui.painter().galley(r.min, g, P.text);
    let Some(p) = resp.hover_pos().map(|p| p - r.min) else { return };
    let (row, col) = ((p.y / tall) as usize, (p.x / wide) as usize);
    if (12..59).contains(&col) && let Some(v) = b.get(row * 16 + (col - 12) / 3..).filter(|v| !v.is_empty()) {
        let at = row * 16 + (col - 12) / 3;
        let box_ = Rect::from_min_size(r.min + vec2((12 + (at % 16) * 3) as f32 * wide - 2.0, row as f32 * tall), vec2(wide * 2.0 + 4.0, tall));
        ui.painter().rect_stroke(box_, 3.0, egui::Stroke::new(1.0, P.corona), egui::StrokeKind::Outside);
        let le = |n: usize| v.get(..n).map(|v| v.iter().rev().fold(0u64, |a, x| a << 8 | u64::from(*x)));
        let mut text = format!("{} 0x{at:X}", t.tx("Byte", "Byte"));
        for n in [1, 2, 4] {
            if let Some(v) = le(n) {
                text += &format!("\nu{}  {}", n * 8, whole(t, v));
            }
        }
        resp.on_hover_text_at_pointer(RichText::new(text).font(theme::mono(12.0)));
    }
}

/// Bytes written as hexadecimal pairs, with any spacing between them.
fn hex_bytes(s: &str) -> Option<Vec<u8>> {
    let d: Vec<u32> = s.chars().filter(|c| !c.is_whitespace()).map(|c| c.to_digit(16)).collect::<Option<_>>()?;
    (d.len() % 2 == 0).then(|| d.chunks(2).map(|c| (c[0] * 16 + c[1]) as u8).collect())
}

/// Rows of 16 bytes that change, with one row of context.
fn changed_rows(before: &[u8], after: &[u8]) -> Vec<usize> {
    let total = before.len().max(after.len()).div_ceil(16);
    let row = |b: &[u8], r: usize| b.get(r * 16..((r + 1) * 16).min(b.len())).unwrap_or(&[]).to_vec();
    let diff: Vec<bool> = (0..total).map(|r| row(before, r) != row(after, r)).collect();
    (0..total).filter(|r| diff[r.saturating_sub(1)..(r + 2).min(total)].iter().any(|d| *d)).collect()
}

/// One write of a repair: what is there and what will be, side by side, with the bytes that change in colour.
fn write_diff(ui: &mut Ui, t: &I18n, w: &Value) {
    ui.add_space(6.0);
    ui.label(RichText::new(format!("LBA {} · {} · {} {} · {} {}", n(&w["lba"]), engine_text(t, s(&w["what"])), n(&w["sectors"]), t.t("rescue.sectors"), n(&w["changed_bytes"]), t.t("rescue.guard.bytesChanged"))).font(theme::semibold(12.5)));
    let (a, b) = (hex_bytes(s(&w["before_hex"])).unwrap_or_default(), hex_bytes(s(&w["after_hex"])).unwrap_or_default());
    let rows = changed_rows(&a, &b);
    if rows.is_empty() {
        ui::help(ui, t.t("rescue.guard.sameFirst"));
        return;
    }
    let side = |ui: &mut Ui, name: &str, d: &[u8], other: &[u8], color: Color32| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(RichText::new(name).size(11.5).color(P.muted));
            let mut job = egui::text::LayoutJob::default();
            let mut add = |s: &str, c: Color32| job.append(s, 0.0, egui::TextFormat::simple(theme::mono(11.0), c));
            for r in rows.iter().take(40) {
                add(&format!("{:04X}  ", r * 16), P.faint);
                for i in r * 16..((r + 1) * 16).min(d.len()) {
                    add(&format!("{:02X} ", d[i]), if other.get(i) == Some(&d[i]) { P.muted } else { color });
                }
                add("\n", P.muted);
            }
            ui.add(egui::Label::new(job).extend());
        });
    };
    let both = |ui: &mut Ui| {
        side(ui, t.tx("Agora", "Now"), &a, &b, P.bad);
        ui.add_space(14.0);
        side(ui, t.tx("Depois", "After"), &b, &a, P.ok);
    };
    if ui.available_width() < 700.0 { ui.vertical(both); } else { ui.horizontal_top(both); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{alone, pc, screen_with, still};
    use dh_core::drive::Role;
    use dh_core::sensors::Snapshot;
    use egui_kittest::{Harness, kittest::Queryable};
    use serde_json::json;

    /// The page looking at one disk of a PC that stands still. The engine says that the first `system` ones start Windows.
    fn at(n: usize, view: View, system: usize, s: Snapshot) -> Harness<'static, Page> {
        let l: Vec<Value> = (0..s.drives.len()).map(|i| json!({ "index": i, "identity": format!("id{i}"), "is_system": i < system })).collect();
        let info = json!({ "ok": true, "scheme": "gpt", "sector_size": 512, "gpt": { "primary": { "present": true, "valid": true }, "backup": { "present": true, "valid": true } }, "mbr": { "signature_ok": true } });
        let page = Page { view, seen: marks(&s.drives), drives: Some(json!({ "ok": true, "drives": l })), target: format!("disk:{n}"), info: Some(info), ..Default::default() };
        let mut h = screen_with(page, Lang::Pt, still(s));
        h.run_steps(3);
        h
    }
    fn there(h: &Harness<'static, Page>, what: &str) -> bool {
        h.query_all_by_label_contains(what).next().is_some()
    }

    #[test]
    fn the_first_view_shows_the_disks_and_what_can_be_done() {
        let _turn = alone();
        let mut h = at(2, View::Home, 2, pc());
        for what in ["KINGSTON SNV3S1000G, C:, Saudável, 46 °C", "WDC WD20EZRZ, E:, Atenção  ·  3 setores não puderam ser lidos, 52 °C", "E:, Dados, NTFS", "Testar superfície", "Particionar. Cria, apaga", "Clonar disco. Copia", "Tabela de partições íntegra"] {
            assert!(there(&h, what), "{what}");
        }
        // the disk of the screen decides what works
        h.state_mut().target = "disk:0".into();
        h.run_steps(2);
        assert!(there(&h, "Particionar. Este disco liga o Windows") && there(&h, "Editar setores. Este disco liga o Windows") && there(&h, "Clonar disco. Copia"));
        // one click chooses, another one on the same card opens everything about it
        for _ in 0..2 {
            h.get_by_label_contains("WDC WD20EZRZ, E:").click();
            h.run_steps(3);
        }
        assert_eq!((h.state().target.as_str(), h.state().view), ("disk:2", View::Health));
        assert!(there(&h, "38.211 h") && there(&h, "Mantenha um backup em dia."));
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        assert_eq!(h.state().view, View::Home);
    }
    #[test]
    fn a_pc_whose_disks_all_start_windows_gets_one_calm_line() {
        let _turn = alone();
        let mut s = pc();
        s.drives.truncate(2);
        let h = at(0, View::Home, 2, s.clone());
        assert!(there(&h, "Os discos deste PC ligam o Windows") && there(&h, "Testar superfície") && !there(&h, "Clonar disco") && !there(&h, "Particionar."));
        // the engine did not say which one it is
        let mut h = at(0, View::Home, 0, s);
        h.state_mut().drives = Some(json!({ "ok": true, "drives": [{ "index": 0 }, { "index": 1 }] }));
        h.run_steps(2);
        assert!(there(&h, "Sem saber qual é o disco do Windows") && !there(&h, "Clonar disco"));
    }
    #[test]
    fn another_page_opens_a_disk() {
        let _turn = alone();
        use dh_core::Page as _;
        let mut page = Page::default();
        page.open_tab("disk:3");
        assert_eq!((page.view, page.want.as_deref()), (View::Home, Some("disk:3")));
        for (tab, view) in [("partitions", View::Parts), ("guard", View::Repair), ("boot", View::Repair), ("editor", View::Editor), ("sectors", View::Sectors), ("carve", View::Carve), ("surface", View::Surface), ("health", View::Health), ("clone", View::Clone), ("image", View::Image), ("restore", View::Restore)] {
            page.open_tab(tab);
            assert_eq!(page.view, view);
        }
        let mut h = at(0, View::Home, 2, pc());
        h.state_mut().open_tab("disk:3");
        h.run_steps(2);
        assert_eq!(h.state().target, "disk:3");
        h.state_mut().open_tab("disk:9");
        h.run_steps(2);
        assert_eq!(h.state().target, "disk:3", "there is no such disk");
        h.state_mut().editor.edit = Some("00".into());
        h.state_mut().open_tab("disk:0");
        h.run_steps(2);
        assert_eq!((h.state().target.as_str(), h.state().editor.edit.is_some()), ("disk:3", true), "a sector being edited is not thrown away");
        assert!(there(&h, "Voltar à edição"));
    }
    /// The rule of the owner: never the disk of Windows, never a copy or a partition where a system may start from, and not
    /// knowing means no.
    #[test]
    fn what_may_be_written_to() {
        let list = json!({ "drives": [{ "index": 0, "is_system": true }, { "index": 1, "is_system": false }, { "index": 2 }] });
        let l = Some(&list);
        assert_eq!((no_write(l, "disk:0"), no_write(l, "disk:1"), no_write(l, r"C:\a.img")), (Some(No::Windows), None, None));
        assert_eq!([no_write(l, "disk:2"), no_write(l, "disk:3"), no_write(None, "disk:1")], [Some(No::Unknown); 3]);
        let d = |table, role| Drive { table, parts: vec![Part { role, ..Default::default() }], ..Default::default() };
        assert_eq!(no_erase(l, "disk:1", &d("GPT", Role::Basic)), None);
        assert_eq!(no_erase(l, "disk:1", &d("GPT", Role::Esp)), Some(No::Efi));
        assert_eq!(no_erase(l, "disk:1", &d("", Role::Basic)), Some(No::Unknown), "its table was not read");
        assert_eq!([no_erase(l, "disk:0", &d("GPT", Role::Basic)), no_erase(None, "disk:1", &d("GPT", Role::Basic))], [Some(No::Windows), Some(No::Unknown)]);
    }
    #[test]
    fn a_copy_cannot_choose_a_disk_that_starts_a_system() {
        let _turn = alone();
        let mut s = pc();
        s.drives[2].parts[0].role = Role::Esp;
        let mut h = at(1, View::Clone, 1, s);
        assert_eq!(h.state().cloner.form.source, "disk:1");
        for (name, why) in [("KINGSTON SNV3S1000G", "Este disco liga o Windows"), ("WDC WD20EZRZ", "Tem uma partição de inicialização"), ("SanDisk Ultra", "G:")] {
            h.get_by_label_contains("Escolher o disco.").click();
            h.run_steps(4);
            h.get_all_by_label_contains(&format!("{name}. {why}")).next().unwrap().click();
            h.run_steps(4);
            if name == "SanDisk Ultra" {
                assert_eq!(h.state().cloner.form.target, "disk:3");
            } else {
                assert_eq!(h.state().cloner.form.target, "", "{name}");
                h.key_press(egui::Key::Escape);
                h.run_steps(4);
            }
        }
        // the check that the choice above started answers over the made-up one below
        for _ in 0..500 {
            if !h.state().cloner.checking.running() && !h.state().cloner.look.running() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            h.run_steps(1);
        }
        assert!(!there(&h, "continua gravando nele"), "the disk being copied is not the one of Windows");
        let c = &mut h.state_mut().cloner;
        (c.form.source, c.form.target) = ("disk:0".into(), "disk:3".into());
        c.looked = ("disk:0".into(), "disk:3".into());
        c.checked = Some((c.form.clone(), json!({ "ok": true, "bytes": 1, "target_bytes": 1, "digest": "x" })));
        h.run_steps(2);
        assert!(there(&h, "continua gravando nele"), "files may change during the copy");
        h.state_mut().cloner.form.source = "disk:1".into();
        // nor is one erased that turned out to start a system after it was chosen and checked
        for (target, erase) in [("disk:3", true), ("disk:2", false), ("disk:0", false)] {
            let c = &mut h.state_mut().cloner;
            c.form.target = target.into();
            c.looked = (c.form.source.clone(), target.into());
            c.checked = Some((c.form.clone(), json!({ "ok": true, "bytes": 1, "target_bytes": 1, "digest": "x" })));
            h.run_steps(2);
            assert_eq!((there(&h, "Apagar e clonar"), there(&h, "só lido") || there(&h, "só o lê")), (erase, !erase), "{target}");
        }
    }
    /// "Only a partition" chosen while the whole disk was being checked must not leave the whole disk ready to be erased.
    #[test]
    fn a_check_of_another_choice_is_thrown_away() {
        let whole = Copy { source: "disk:1".into(), target: "disk:3".into(), verify: true, ..Default::default() };
        let asked = Copy { target_id: "x".into(), ..whole.clone() };
        let ok = || Ok((asked.clone(), json!({ "ok": true })));
        assert_eq!(current(&whole, ok()).unwrap().0.target_id, asked.target_id);
        assert!(current(&Copy { target_part: Some(2), ..whole.clone() }, ok()).is_none());
        assert!(current(&Copy { source: "disk:2".into(), ..whole.clone() }, ok()).is_none());
        assert_eq!(current(&whole, Err(())), Some((whole.clone(), Value::Null)), "it is said, not tried for ever");
    }
    /// A list that failed in between does not hide that the number went to another disk.
    #[test]
    fn a_swapped_disk_is_seen_after_a_failed_list() {
        let _turn = alone();
        let list = |id: &str| json!({ "ok": true, "drives": [{ "index": 2, "identity": id, "is_system": false }] });
        let mut p = Page { target: "disk:2".into(), view: View::Clone, ..Default::default() };
        p.cloner.form.target = "disk:2".into();
        let ctx = egui::Context::default();
        p.listed(&ctx, list("A"));
        p.listed(&ctx, json!({ "ok": false }));
        assert_eq!(p.cloner.form.target, "disk:2");
        p.listed(&ctx, list("B"));
        assert_eq!(p.cloner.form.target, "", "what was chosen was the other disk");
    }
    /// The smallest window of DarkHub, a plan with many sectors, and still everything can be read and clicked.
    #[test]
    fn the_review_fits_in_the_smallest_window() {
        let _turn = alone();
        for lang in [Lang::Pt, Lang::En] {
            let t = I18n::new(lang);
            let write = |lba: u64| json!({ "lba": lba, "what": "GPT protetivo", "sectors": 1, "changed_bytes": 512, "before_hex": "00".repeat(512), "after_hex": "01".repeat(512) });
            let plan = json!({ "notes": ["GPT primário reconstruído a partir do secundário (LBA 1).", "LBA 0 estava sem assinatura: um MBR protetivo também será gravado."], "writes": [write(0), write(1), write(2)] });
            let s = pc();
            let l: Vec<Value> = (0..4).map(|i| json!({ "index": i, "identity": format!("id{i}"), "is_system": i < 2 })).collect();
            let mut page = Page { view: View::Repair, seen: marks(&s.drives), drives: Some(json!({ "ok": true, "drives": l })), target: "disk:2".into(), ..Default::default() };
            page.review = Some(Review { title: t.t("rescue.guard.apply").into(), repair: Repair::new("disk:2", "id2", "gpt", &["restore-gpt"]), plan, ack: false, typed: String::new(), job: Job::default(), done: None });
            let mut h = screen_with(page, lang, still(s));
            h.set_size(vec2(960.0, 600.0));
            h.run_steps(5);
            for what in ["rescue.guard.ack", "rescue.guard.apply", "rescue.close"] {
                let r = h.get_all_by_label(t.t(what)).last().unwrap().rect();
                assert!(r.top() >= 0.0 && r.bottom() <= 600.0, "{what} at {r:?}");
            }
        }
    }
    /// What went wrong with a copy or a search, said with what to do about it.
    #[test]
    fn a_full_or_wrong_place_in_words() {
        for lang in [Lang::Pt, Lang::En] {
            let t = I18n::new(lang);
            for code in ["disk_full", "no_room", "image_cut", "image_inside"] {
                assert_ne!(error_text(&t, &json!({ "ok": false, "code": code, "error": "raw" })), "raw");
            }
            assert!(copy_text(&t, View::Image, &json!({ "ok": false, "code": "disk_full" })).0.contains('\n'));
            assert!(!copy_text(&t, View::Image, &json!({ "ok": false, "code": "no_room" })).0.contains('\n'), "an image of before is still good");
        }
    }
    /// The folder of the button is the one of the search, not the one picked for the next.
    #[test]
    fn the_files_are_where_they_went() {
        let _turn = alone();
        let mut h = at(2, View::Home, 2, pc());
        let c = &mut h.state_mut().carver;
        (c.went, c.out) = (Some("C:\\a".into()), Some("C:\\b".into()));
        c.job.start(&egui::Context::default(), || json!({ "ok": true, "total_files": 1 }));
        crate::testkit::wait(&mut h, "1 arquivo recuperado");
        assert_eq!(h.state().ended.as_ref().unwrap().folder, Some("C:\\a".into()));
    }
    /// A long job is seen, and stopped, from the first view and from its tool; the other disks go on.
    #[test]
    fn a_running_job_is_always_in_sight() {
        let _turn = alone();
        let slot = disk::Slot::take("surface", "disk:2");
        let mut h = at(0, View::Home, 2, pc());
        assert!(there(&h, "WDC WD20EZRZ") && there(&h, "Cancelar"));
        h.state_mut().view = View::Surface;
        h.state_mut().target = "disk:2".into();
        h.run_steps(2);
        assert!(there(&h, "Testando a superfície") && there(&h, "Cancelar"));
        drop(slot);
        h.run_steps(2);
        assert!(!there(&h, "Cancelar"));
    }
    #[test]
    fn results_in_a_sentence() {
        let t = I18n::new(Lang::Pt);
        let f = |v: Value| surface_text(&t, &v, "2 TB");
        assert_eq!(f(json!({ "ok": true, "complete": true, "bad": 0, "slow": 0, "very_slow": 0 })), ("Nenhum defeito em 2 TB.".into(), State::Healthy));
        assert_eq!(f(json!({ "ok": true, "complete": true, "bad": 1, "slow": 2, "very_slow": 1 })), ("1 área que não pôde ser lida em 2 TB. 3 áreas lentas.".into(), State::Failing));
        assert_eq!(f(json!({ "ok": true, "complete": false, "bad": 0, "slow": 0, "very_slow": 0 })), ("Nenhum defeito. O teste parou antes do fim.".into(), State::Attention));
        assert_eq!(f(json!({ "ok": false, "code": "device_gone" })).1, State::Failing);
        assert_eq!(carve_text(&t, &json!({ "ok": true, "total_files": 0 })), "Nenhum arquivo encontrado");
        assert_eq!(carve_text(&t, &json!({ "ok": true, "total_files": 1200, "total_bytes": 1 << 20 })), "1.200 arquivos recuperados  ·  1,0 MB");
        let c = |v: Value| copy_text(&t, View::Clone, &v);
        assert_eq!(c(json!({ "ok": true, "bytes": 1 << 30, "seconds": 75.0, "verified": true })), ("Cópia pronta: 1,0 GB em 1 min 15 s. Conferida: é idêntica à origem.".into(), State::Healthy));
        assert_eq!([c(json!({ "ok": true, "bad_sectors": 2 })).1, c(json!({ "ok": true, "verified": false })).1, c(json!({ "ok": true, "cancelled": true })).1, c(json!({ "ok": false, "code": "io_error" })).1], [State::Attention, State::Failing, State::Attention, State::Failing]);
        assert_eq!([left(&t, 20), left(&t, 600), left(&t, 7300)], ["falta menos de 1 min", "faltam 10 min", "faltam 2 h 2 min"]);
        assert_eq!([took(&t, 9), took(&t, 3601)], ["9 s", "1 h 0 min"]);
        let info = json!({ "sector_size": 512, "layout": [{ "kind": "unallocated", "start_lba": 34 }, { "index": 3, "start_lba": 2048 }] });
        assert_eq!([slot(Some(&info), Some(1 << 20)), slot(Some(&info), Some(34 * 512)), slot(None, Some(1 << 20)), slot(Some(&info), None)], [Some(3), None, None, None]);
    }

    fn write_from_screen(h: &mut Harness<'static, Page>, t: &I18n) {
        h.get_by_label(t.t("rescue.guard.apply")).click();
        crate::testkit::wait(h, t.t("rescue.guard.done"));
        h.run_steps(3); // the window grew: its buttons are in another place
    }

    /// The whole repair on an image file: preview, acknowledge, write, check the byte.
    #[test]
    fn repairs_an_image_from_the_screen() {
        let _turn = alone();
        use dh_core::Page as _;
        let file = std::env::temp_dir().join(format!("dh-screen-{}.img", std::process::id()));
        let mut b = vec![0u8; 4 << 20];
        b[440..444].copy_from_slice(&[1, 2, 3, 4]);
        b[450] = 7; // one NTFS partition at LBA 2048 with 4096 sectors
        b[454..458].copy_from_slice(&2048u32.to_le_bytes());
        b[458..462].copy_from_slice(&4096u32.to_le_bytes());
        b[510..512].copy_from_slice(&[0x55, 0xaa]);
        std::fs::write(&file, &b).unwrap();
        let t = I18n::new(Lang::En);
        let mut page = Page { target: file.display().to_string(), image: file.display().to_string(), drives: Some(json!({ "ok": true, "drives": [] })), ..Default::default() };
        page.open_tab("boot");
        page.info = Some(disk::engine(&["inspect", &page.target]));
        let mut h = screen_with(page, Lang::En, still(Snapshot::default()));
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
        let _turn = alone();
        use dh_core::Page as _;
        let file = std::env::temp_dir().join(format!("dh-edit-{}.img", std::process::id()));
        let b = vec![0u8; 1 << 20];
        std::fs::write(&file, &b).unwrap();
        let t = I18n::new(Lang::En);
        let mut page = Page { target: file.display().to_string(), image: file.display().to_string(), drives: Some(json!({ "ok": true, "drives": [] })), ..Default::default() };
        page.open_tab("editor");
        page.info = Some(disk::engine(&["inspect", &page.target]));
        page.editor.sector = Some(disk::engine(&["read-sector", &page.target, "--lba=3"]));
        let mut h = screen_with(page, Lang::En, still(Snapshot::default()));
        crate::testkit::wait(&mut h, "Edit this sector");
        h.state_mut().drives = Some(json!({ "ok": true, "drives": [{ "index": 0, "is_system": true }] }));
        let me = std::mem::replace(&mut h.state_mut().target, "disk:0".into());
        h.run_steps(2);
        h.get_by_label("Edit this sector").click();
        h.step();
        assert!(h.state().editor.edit.is_none(), "the Windows disk");
        h.state_mut().target = me;
        h.step();
        h.get_by_label("Edit this sector").click();
        h.run_steps(2);
        let text = h.state().editor.edit.clone().unwrap();
        assert_eq!((hex_bytes(&text).unwrap().len(), text.lines().count()), (512, 32));
        h.state_mut().editor.edit = Some(text[2..].into());
        crate::testkit::wait(&mut h, "there are 511 here");
        h.state_mut().editor.edit = Some(format!("AB{}", &text[2..]));
        crate::testkit::wait(&mut h, "1 bytes change");
        h.get_by_label("Review before writing").click();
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
        let (a, mut b) = ([0; 512], [0; 512]);
        b[100] = 0xff; // row 6
        assert_eq!(changed_rows(&a, &b), [5, 6, 7]);
        assert!(changed_rows(&a, &a).is_empty());
        assert_eq!(changed_rows(&[], &[0]), [0]);
    }
}
