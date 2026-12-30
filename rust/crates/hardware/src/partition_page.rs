//! Partitioning in Disk Studio: the map is what is chosen from, an operation shows how the disk will look while it is being filled
//! in, and nothing is written before the review, which asks for the name of the disk.
use crate::disk::{self, Slot};
use crate::disk_map::{self, Piece};
use crate::partition::*;
use dh_core::drive::{self, Drive};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use eframe::egui::{self, Align, Layout, RichText, Stroke, StrokeKind, Ui, vec2};

#[derive(Clone, Copy, PartialEq, Default)]
enum Form {
    #[default]
    None,
    Format,
    Resize,
    Letter,
}

struct Review {
    title: String,
    /// The piece that changes.
    at: Option<u64>,
    /// What the window shows; the plan is given away when it runs.
    before: Disk,
    after: Disk,
    planning: Job<Result<Plan, (&'static str, String)>>,
    plan: Option<Plan>,
    /// The answer of the rules; until then the window only shows what would change.
    verdict: Option<Verdict>,
    error: Option<(&'static str, String)>,
    typed: String,
    ack: bool,
    job: Job<Outcome>,
    done: Option<Outcome>,
}

#[derive(Default)]
pub struct Partitions {
    listing: Option<Result<Listing, String>>,
    job: Job<Result<Listing, String>>,
    shown: Option<u32>,
    /// The start of the chosen piece of the map.
    pick: Option<u64>,
    form: Form,
    mb: u64,
    fs: Option<Fs>,
    label: String,
    letter: Option<char>,
    full: bool,
    limits: Option<Result<(u64, u64), String>>,
    limits_job: Job<Result<(u64, u64), String>>,
    review: Option<Review>,
    /// A change was made: the rest of the page reads the disk again.
    pub changed: bool,
}

/// The map of a disk of the listing. The frame of the logical partitions is left out when it has any: it is not a place of its own.
fn pieces(d: &Disk) -> Vec<Piece> {
    let frame = |p: &Part| p.role == Role::Extended && d.parts.iter().any(|q| q.offset > p.offset && q.offset < p.offset + p.size);
    let part = |p: &Part| drive::Part { number: p.number.unwrap_or(0), offset: p.offset, size: p.size, role: p.role, windows: p.windows, letter: p.letter, label: p.label.clone(), fs: p.fs.clone().unwrap_or_default(), free: p.free, ..Default::default() };
    let mut l: Vec<Piece> = d.parts.iter().filter(|p| !frame(p)).map(|p| part(p).into()).collect();
    l.extend(d.free.iter().map(|g| Piece { offset: g.offset, size: g.size, part: None }));
    l.sort_by_key(|p| p.offset);
    l
}
fn coded(t: &I18n, kind: &str, code: &str) -> String {
    if code == "table_recoverable" {
        return t.tx("Há restos de uma tabela de partições neste disco. Use antes \"Reparar tabela\" para tentar recuperar.", "This disk has remains of a partition table. First use \"Repair the table\" to try to recover it.").into();
    }
    t.t(&format!("rescue.part.{kind}.{code}")).into()
}

/// The detail of an error in words. Codes of `Req::valid` and `verify`; anything else is Windows' own text.
fn detail(t: &I18n, d: &str) -> String {
    let one = |x: &str| {
        let (code, at) = x.split_once(':').unwrap_or((x, ""));
        let at = at.parse::<u64>().ok();
        let say = match (code, at) {
            ("label", None) => t.tx("O nome é longo demais para este sistema de arquivos ou tem caracteres que o Windows não aceita.", "The name is too long for this file system or has characters Windows does not accept."),
            ("size", None) => t.tx("O tamanho não é válido.", "The size is not valid."),
            ("letter", None) => t.tx("A letra não é válida.", "The letter is not valid."),
            ("unread", None) => t.tx("O disco não respondeu na conferência.", "The disk did not answer the check."),
            ("style", None) => t.tx("O disco não ficou como GPT.", "The disk did not become GPT."),
            ("missing", Some(_)) => t.tx("Falta uma partição", "A partition is missing"),
            ("extra", Some(_)) => t.tx("Há uma partição a mais", "There is one partition too many"),
            ("size", Some(_)) => t.tx("Uma partição ficou com outro tamanho", "A partition has another size"),
            ("fs", Some(_)) => t.tx("Uma partição ficou com outro sistema de arquivos", "A partition has another file system"),
            ("letter", Some(_)) => t.tx("Uma partição ficou com outra letra", "A partition has another letter"),
            _ => return None,
        };
        Some(at.map_or(say.into(), |a| format!("{say} ({} {}).", t.tx("a", "at"), t.bytes(a as f64))))
    };
    d.split(", ").map(one).collect::<Option<Vec<_>>>().map_or(d.into(), |v| v.join("\n"))
}
fn error_words(t: &I18n, code: &str, d: &str) -> String {
    let text = detail(t, d);
    // the general text for these says less than the detail
    if code == "bad_op" && text != d { text } else { format!("{} {text}", coded(t, "err", code)).trim_end().into() }
}

impl Partitions {
    pub fn forget(&mut self) {
        // also the reading that may be under way: it started before the change
        (self.listing, self.job) = (None, Job::default());
    }
    /// A window of its own is open over the page.
    pub fn asking(&self) -> bool {
        self.review.is_some()
    }

    fn look(&mut self, ctx: &egui::Context, title: String, d: &Disk, op: Op) {
        let req = Req { disk: d.number, op };
        let mut r = Review { title, at: self.pick, before: d.clone(), after: predict(&req, d), planning: Job::default(), plan: None, verdict: None, error: None, typed: String::new(), ack: false, job: Job::default(), done: None };
        let seen = fingerprint(d);
        r.planning.start(ctx, move || plan(&Windows, req, &seen));
        self.review = Some(r);
    }

    /// `on`: `None` for the file of an image.
    pub fn show(&mut self, ui: &mut Ui, t: &I18n, on: Option<&Drive>) {
        let ctx = ui.ctx().clone();
        let Some(on) = on else {
            ui::help(ui, t.t("rescue.part.image"));
            return;
        };
        if self.shown != Some(on.number) {
            (self.shown, self.pick, self.form) = (Some(on.number), None, Form::None);
        }
        // not while a change is reviewed or made: a failure to read would take its window away
        if self.listing.is_none() && self.review.is_none() && !self.job.running() {
            self.job.start(&ctx, || Windows.list());
        }
        if let Some(r) = self.job.poll() {
            self.listing = Some(r.unwrap_or_else(|_| Err(String::new())));
        }
        if let Some(r) = self.limits_job.poll() {
            let r = r.unwrap_or_else(|_| Err(String::new()));
            if let Ok((min, max)) = r {
                self.mb = self.mb.clamp(min.div_ceil(MIB), (max / MIB).max(min.div_ceil(MIB)));
            }
            self.limits = Some(r);
        }
        let (d, used) = match &self.listing {
            Some(Err(e)) => {
                let text = format!("{} {e}", t.t("rescue.part.fail"));
                if ui::waiting(ui, t, Some(text.trim_end()), 0, 0.0) {
                    self.listing = None;
                }
                return;
            }
            Some(Ok(l)) => match l.disks.iter().find(|d| d.number == on.number) {
                Some(d) => (Some(d.clone()), l.used_letters.clone()),
                None => {
                    ui::help(ui, t.t("rescue.part.noDisk"));
                    return;
                }
            },
            // the map is there at once; what Windows still has to say comes after
            None => (None, vec![]),
        };
        // without its table, a disk that is full would be shown as free
        let read = d.is_some() || !on.table.is_empty();
        let l = d.as_ref().map_or_else(|| if read { disk_map::pieces(&on.parts, on.size.unwrap_or(0)) } else { vec![] }, pieces);
        let empty = d.as_ref().is_some_and(|d| d.style == "RAW" && d.parts.is_empty());
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.horizontal(|ui| {
                ui::section(ui, t.tx("Mapa do disco", "Map of the disk"));
                ui::at_right(ui, |ui| disk_map::legend(ui, t, &l));
            });
            if !read {
                ui::skeleton(ui, vec2(ui.available_width(), disk_map::MAP));
            } else if l.is_empty() {
                ui::help(ui, t.t("rescue.part.empty"));
            }
            if let Some(at) = disk_map::map(ui, t, &l, self.pick, d.is_some() && !empty) {
                self.choose(d.as_ref(), at);
            }
            let Some(d) = &d else {
                ui.horizontal(|ui| {
                    ui::spinner(ui);
                    ui::help(ui, t.tx("Conferindo letras, espaço e criptografia...", "Checking letters, space and encryption..."));
                });
                return;
            };
            if empty {
                return;
            }
            match l.iter().find(|p| Some(p.offset) == self.pick) {
                Some(p) => self.chosen(ui, t, d, p, &used),
                None if d.view_only() => { ui::help(ui, t.tx("Clique em uma parte do mapa para ver os detalhes dela.", "Click a part of the map to see its details.")); }
                None => { ui::help(ui, t.tx("Clique em uma partição ou em um espaço livre para ver o que dá para fazer.", "Click a partition or some free space to see what can be done.")); }
            }
        });
        if let Some(d) = d.filter(|d| !d.view_only()) {
            if empty {
                self.init(ui, t, &d);
            } else {
                self.form(ui, t, &d, &used);
            }
        }
        self.show_review(&ctx, t);
    }

    fn choose(&mut self, d: Option<&Disk>, at: u64) {
        // a late answer about the sizes of another partition would change the one that is typed here
        (self.pick, self.form, self.limits_job) = (Some(at), Form::None, Job::default());
        if let Some(g) = d.and_then(|d| d.free.iter().find(|g| g.offset == at)) {
            self.mb = align(*g).size / MIB;
            (self.label, self.letter) = Default::default();
        }
    }

    /// What the chosen piece is, and what can be done with it.
    fn chosen(&mut self, ui: &mut Ui, t: &I18n, d: &Disk, piece: &Piece, used: &[char]) {
        let ctx = ui.ctx().clone();
        let part = d.parts.iter().find(|p| piece.part.is_some() && p.offset == piece.offset);
        let mut l = vec![];
        if let Some(p) = part {
            l.extend([disk_map::role_name(t, p.role).to_string(), p.fs.clone().unwrap_or_default()]);
        }
        l.push(t.bytes(piece.size as f64));
        if let Some(p) = part {
            l.extend(p.free.map(|f| t.tx("{n} livres", "{n} free").replace("{n}", &t.bytes(f as f64))));
            l.extend(p.pagefile.then(|| t.t("rescue.part.pagefile").to_string()));
            let lock = match p.bitlocker {
                BitLocker::On => t.t("rescue.part.bl.on"),
                BitLocker::Off => t.t("rescue.part.bl.off"),
                BitLocker::Unknown => t.t("rescue.part.bl.unknown"),
                BitLocker::NoVolume => "",
            };
            l.extend((!lock.is_empty()).then(|| format!("BitLocker: {lock}")));
            l.extend(p.number.map(|n| t.tx("partição {n}", "partition {n}").replace("{n}", &n.to_string())));
        }
        l.retain(|s| !s.is_empty());
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 38.0), Layout::left_to_right(Align::Center), |ui| ui::lines(ui, &disk_map::title(t, piece), &l.join("  ·  ")));
        let Some(p) = part.filter(|_| !d.view_only()) else { return };
        let Some(number) = p.number else { return };
        let was = self.form;
        ui.horizontal(|ui| {
            for (f, icon, k) in [(Form::Format, "Eraser", "format"), (Form::Resize, "Expand", "resize"), (Form::Letter, "Type", "letter")] {
                let on = self.form == f;
                let text = coded(t, "op", k);
                let r = ui::act(ui, icon, &text, true);
                if on {
                    ui.painter().rect_stroke(r.rect, 8.0, Stroke::new(1.0, P.corona.gamma_multiply(0.65)), StrokeKind::Inside);
                }
                r.ctx.accesskit_node_builder(r.id, |n| n.set_selected(on));
                if r.clicked() {
                    self.form = if on { Form::None } else { f };
                }
            }
            if ui::risk(ui, "Trash2", t.t("rescue.part.op.delete"), !disk::busy()).clicked() {
                self.look(&ctx, format!("{} {}", t.t("rescue.part.op.delete"), disk_map::title(t, piece)), d, Op::Delete { part: number });
            }
        });
        if was != self.form {
            self.mb = p.size / MIB;
            self.label = p.label.clone();
            self.letter = ('D'..='Z').find(|l| !used.contains(l));
            if self.form == Form::Resize && fixed(p).is_none() {
                self.limits = None;
                let disk = d.number;
                self.limits_job.start(&ctx, move || Windows.limits_of(disk, number));
            }
        }
    }

    fn init(&mut self, ui: &mut Ui, t: &I18n, d: &Disk) {
        let ctx = ui.ctx().clone();
        ui::card(ui, |ui| {
            ui::section(ui, t.t("rescue.part.init.title"));
            ui::help(ui, t.tx("Este disco ainda não tem uma tabela de partições. Prepará-lo grava uma tabela GPT vazia, e depois dá para criar partições. Se ele tinha arquivos, use antes \"Reparar tabela\" para procurar as partições perdidas.", "This disk has no partition table yet. Preparing it writes an empty GPT, and then partitions can be created. If it had files, first use \"Repair the table\" to look for the lost partitions."));
            if ui::go(ui, "Plus", t.t("rescue.part.init.action"), !disk::busy()).clicked() {
                self.look(&ctx, t.t("rescue.part.init.action").into(), d, Op::Init);
            }
        });
    }

    /// The fields of the operation, with the disk as it would be.
    fn form(&mut self, ui: &mut Ui, t: &I18n, d: &Disk, used: &[char]) {
        let ctx = ui.ctx().clone();
        let Some(at) = self.pick else { return };
        let gap = d.free.iter().find(|g| g.offset == at).map(|g| align(*g));
        let part = d.parts.iter().find(|p| p.offset == at && p.number.is_some());
        let title = match (gap, part, self.form) {
            (Some(_), ..) => t.t("rescue.part.op.create").to_string(),
            (_, Some(_), Form::Format) => coded(t, "op", "format"),
            (_, Some(_), Form::Resize) => coded(t, "op", "resize"),
            (_, Some(_), Form::Letter) => coded(t, "op", "letter"),
            _ => return,
        };
        let title = match part.filter(|_| gap.is_none()) {
            Some(p) => format!("{title} {}", p.letter.map_or(format!("#{}", p.number.unwrap_or(0)), |l| format!("{l}:"))),
            None => title,
        };
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            ui::section(ui, &title);
            let op = if let Some(g) = gap {
                // Windows does not format a larger one as FAT32
                let max = (g.size / MIB).min(self.fs.and_then(Fs::max_size).map_or(u64::MAX, |m| m / MIB));
                self.size_field(ui, t, MIN_PARTITION / MIB, max);
                self.fs_field(ui, t);
                ui.horizontal(|ui| {
                    self.label_field(ui, t);
                    ui.add_space(14.0);
                    self.letter_field(ui, t, used, true);
                });
                Some(Op::Create { offset: g.offset, size: self.mb * MIB, fs: self.fs.unwrap_or(Fs::Ntfs), label: self.label.clone(), letter: self.letter })
            } else {
                let Some(p) = part else { return };
                let number = p.number.unwrap_or(0);
                match self.form {
                    Form::Format => {
                        self.fs_field(ui, t);
                        self.label_field(ui, t);
                        ui::check(ui, &mut self.full, t.t("rescue.part.fullFormat"));
                        Some(Op::Format { part: number, fs: self.fs.unwrap_or(Fs::Ntfs), label: self.label.clone(), full: self.full })
                    }
                    Form::Resize => match (fixed(p), self.limits.clone()) {
                        (Some(why), _) => {
                            ui::notice(ui, P.warn, &coded(t, "block", why));
                            None
                        }
                        (None, None) => {
                            ui.horizontal(|ui| {
                                ui::spinner(ui);
                                ui::help(ui, t.tx("Vendo até onde ela pode ir...", "Finding out how far it can go..."));
                            });
                            None
                        }
                        (None, Some(Err(e))) => {
                            ui::notice(ui, P.bad, format!("{} {e}", t.t("rescue.part.limitsFail")).trim_end());
                            None
                        }
                        (None, Some(Ok((min, max)))) => {
                            self.size_field(ui, t, min.div_ceil(MIB), max / MIB);
                            (self.mb != p.size / MIB).then_some(Op::Resize { part: number, size: self.mb * MIB })
                        }
                    },
                    _ => {
                        self.letter_field(ui, t, used, false);
                        self.letter.map(|letter| Op::Letter { part: number, letter })
                    }
                }
            };
            if let Some(op @ (Op::Create { .. } | Op::Resize { .. })) = &op {
                ui::help(ui, t.tx("Vai ficar assim", "It will look like this"));
                ui.push_id("after", |ui| disk_map::map(ui, t, &pieces(&predict(&Req { disk: d.number, op: op.clone() }, d)), self.pick, false));
            }
            if ui::go(ui, "Check", t.tx("Revisar antes de aplicar", "Review before applying"), op.is_some() && !disk::busy()).clicked() && let Some(op) = op {
                self.look(&ctx, title.clone(), d, op);
            }
        });
    }

    fn size_field(&mut self, ui: &mut Ui, t: &I18n, min: u64, max: u64) {
        ui.horizontal(|ui| {
            let l = ui.label(t.t("rescue.size"));
            ui.spacing_mut().slider_width = (ui.available_width() - 330.0).max(160.0);
            ui.add_enabled(max > min, egui::Slider::new(&mut self.mb, min..=max.max(min)).suffix(" MB")).labelled_by(l.id);
            ui.label(RichText::new(t.bytes((self.mb * MIB) as f64)).font(theme::semibold(14.0)).color(P.strong));
            ui::help(ui, &t.tx("de {a} a {b}", "from {a} to {b}").replace("{a}", &t.bytes((min * MIB) as f64)).replace("{b}", &t.bytes((max * MIB) as f64)));
        });
    }
    fn fs_field(&mut self, ui: &mut Ui, t: &I18n) {
        let fs = self.fs.get_or_insert(Fs::Ntfs);
        ui.horizontal(|ui| {
            ui.label(t.tx("Sistema de arquivos", "File system"));
            for f in Fs::ALL {
                ui::choice(ui, fs, f, f.name());
            }
            ui::help(ui, match fs {
                Fs::Ntfs => t.tx("Para Windows, programas e jogos.", "For Windows, programs and games."),
                Fs::ExFat => t.tx("Para pendrives usados também em Mac, TV e câmera.", "For sticks also used on a Mac, a TV or a camera."),
                Fs::Fat32 => t.tx("Para aparelhos antigos: até 32 GB, e arquivos de até 4 GB.", "For old devices: up to 32 GB, and files up to 4 GB."),
            });
        });
    }
    fn label_field(&mut self, ui: &mut Ui, t: &I18n) {
        ui.horizontal(|ui| {
            let l = ui.label(t.tx("Nome", "Name"));
            ui.add(egui::TextEdit::singleline(&mut self.label).char_limit(self.fs.unwrap_or(Fs::Ntfs).max_label()).hint_text(t.tx("opcional", "optional")).desired_width(200.0)).labelled_by(l.id);
        });
    }
    fn letter_field(&mut self, ui: &mut Ui, t: &I18n, used: &[char], auto: bool) {
        ui.horizontal(|ui| {
            ui.label(if auto { t.tx("Letra", "Letter") } else { t.t("rescue.part.newLetter") });
            let r = ui::combo("letter").selected_text(self.letter.map_or(t.t("rescue.part.autoLetter").into(), |l| format!("{l}:"))).show_ui(ui, |ui| {
                if auto {
                    ui::choice(ui, &mut self.letter, None, t.t("rescue.part.autoLetter"));
                }
                for l in ('D'..='Z').filter(|l| !used.contains(l)) {
                    ui::choice(ui, &mut self.letter, Some(l), format!("{l}:"));
                }
            }).response;
            crate::name(&r, egui::Role::ComboBox, t.tx("Letra", "Letter"));
        });
    }

    fn show_review(&mut self, ctx: &egui::Context, t: &I18n) {
        let Some(r) = &mut self.review else { return };
        if let Some(p) = r.planning.poll() {
            match p.unwrap_or(Err(("failed", String::new()))) {
                Ok(p) => {
                    (r.before, r.after, r.verdict) = (p.before.clone(), p.after.clone(), Some(p.verdict.clone()));
                    r.plan = Some(p);
                }
                Err(e) => r.error = Some(e),
            }
        }
        if let Some(o) = r.job.poll() {
            r.done = Some(o.unwrap_or(Outcome { error: Some("failed"), ..Default::default() }));
        }
        let busy = r.job.running();
        let mut close = false;
        let m = ui::modal(ctx, egui::Id::unique("partition review")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 120.0).min(780.0));
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.horizontal(|ui| {
                ui::glyph(ui, "SlidersHorizontal", ui::here(ctx).tint, 40.0);
                ui.add_space(6.0);
                let still = r.done.as_ref().is_none_or(|d| d.untouched) && !busy;
                ui::lines(ui, &r.title, &format!("{}{}", r.before.name, if still { format!("  ·  {}", t.t("rescue.part.modal.sub")) } else { String::new() }));
            });
            // in the smallest window the text scrolls, and the buttons stay
            let room = ctx.content_rect().height() - if r.done.is_some() { 330.0 } else { 230.0 };
            egui::ScrollArea::vertical().max_height(room.max(160.0)).show(ui, |ui| {
                // what was refused will not look like anything
                let refused = r.verdict.as_ref().is_some_and(|v| !v.blockers.is_empty());
                for (k, d) in [("rescue.part.modal.before", &r.before), ("rescue.part.modal.after", &r.after)].into_iter().filter(|_| !refused) {
                    ui.label(RichText::new(t.t(k)).font(theme::medium(12.5)).color(P.soft));
                    ui.push_id(k, |ui| disk_map::map(ui, t, &pieces(d), r.at, false));
                }
                match (&r.verdict, &r.error) {
                    (_, Some((code, d))) => ui::notice(ui, P.bad, &error_words(t, code, d)),
                    (None, _) => {
                        ui.horizontal(|ui| {
                            ui::spinner(ui);
                            ui::help(ui, t.tx("Conferindo o disco antes de liberar...", "Checking the disk before allowing it..."));
                        });
                    }
                    (Some(v), _) if !v.blockers.is_empty() => {
                        ui.label(RichText::new(t.t("rescue.part.modal.blocked")).font(theme::semibold(13.5)).color(P.strong));
                        for b in &v.blockers {
                            ui.horizontal(|ui| {
                                ui::icon(ui, "Lock", 14.0, P.bad);
                                ui.add(egui::Label::new(coded(t, "block", b)).wrap());
                            });
                        }
                    }
                    (Some(v), _) if r.done.is_none() => {
                        for w in &v.warnings {
                            ui.horizontal(|ui| {
                                ui::icon(ui, "AlertTriangle", 14.0, P.warn);
                                ui.add(egui::Label::new(coded(t, "warn", w)).wrap());
                            });
                        }
                        if v.data_loss {
                            ui.add_enabled(!busy, ui::Check::new(&mut r.ack, t.t("rescue.part.modal.ack")));
                        }
                        let l = ui.label(format!("{} {}", t.t("rescue.part.modal.type"), r.before.name));
                        ui.add_enabled(!busy, egui::TextEdit::singleline(&mut r.typed).desired_width(f32::INFINITY)).labelled_by(l.id);
                    }
                    _ => {}
                }
            });
            if busy {
                ui.horizontal(|ui| {
                    ui::spinner(ui);
                    ui.label(t.t("rescue.part.modal.running"));
                });
            }
            if let Some(o) = &r.done {
                let mut text = o.error.map_or(t.t("rescue.part.modal.done").into(), |c| coded(t, "err", c));
                for b in &o.blockers {
                    text += &format!("\n{}", coded(t, "block", b));
                }
                if !o.detail.is_empty() {
                    text += &format!("\n{}", detail(t, &o.detail));
                }
                if let Some(b) = &o.backup {
                    text += &format!("\n{} {b}", t.t("rescue.part.modal.backup"));
                }
                ui::notice(ui, if o.error.is_none() { P.ok } else { P.bad }, &text);
            }
            ui.horizontal(|ui| {
                if let Some(v) = r.verdict.as_ref().filter(|v| v.blockers.is_empty() && r.done.is_none()) {
                    let ready = r.typed == r.before.name && (r.ack || !v.data_loss) && !busy;
                    if ui::risk(ui, "Check", t.t("rescue.part.modal.apply"), ready).clicked() && let Some(p) = r.plan.take() {
                        let (typed, ack) = (r.typed.clone(), r.ack);
                        r.job.start(ctx, move || {
                            let Some(_slot) = Slot::take("partition", &format!("disk:{}", p.before.number)) else {
                                return Outcome { error: Some("job_running"), untouched: true, ..Default::default() };
                            };
                            let _awake = disk::Awake::new();
                            apply(&Windows, p, &typed, ack)
                        });
                    }
                }
                close = ui::button(ui, t.t("rescue.close"), !busy).clicked();
            });
        });
        if (close || m.should_close()) && !busy {
            // also when it could not be planned: what is on screen may not be there any more
            let changed = r.done.is_some() || r.error.is_some();
            self.review = None;
            if changed {
                (self.listing, self.pick, self.form, self.changed) = (None, None, Form::None, true);
            }
        }
    }
}


/// Why its size can never change.
fn fixed(p: &Part) -> Option<&'static str> {
    if p.fs.as_deref() != Some("NTFS") { Some("resize_ntfs_only") } else { (p.bitlocker == BitLocker::On).then_some("bitlocker") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;
    use egui_kittest::{Harness, kittest::Queryable};
    const G: u64 = 1 << 30;

    fn part(number: u32, offset: u64, size: u64, role: Role) -> Part {
        Part { number: Some(number), offset, size, guid: String::new(), logical: false, role, letter: Some('E'), is_boot: false, is_system: false, fs: Some("NTFS".into()), label: "Fotos".into(), free: Some(size / 2), volume: None, bitlocker: BitLocker::Off, pagefile: false, windows: false }
    }
    fn disk(parts: Vec<Part>) -> Disk {
        Disk { number: 7, name: "WDC WD20EZRZ".into(), serial: String::new(), unique_id: String::new(), guid: String::new(), bus: "SATA".into(), style: "GPT".into(), size: 1000 * G, sector: 512, is_boot: false, is_system: false, offline: false, read_only: false, clustered: false, unread: false, free: free_gaps(&parts, 1000 * G, "GPT"), parts }
    }
    fn screen(d: Disk) -> Harness<'static, Partitions> {
        screen_of(d, [1026.0, 900.0])
    }
    fn screen_of(d: Disk, size: [f32; 2]) -> Harness<'static, Partitions> {
        let (t, mut first) = (I18n::new(Lang::Pt), true);
        let on = Drive { number: 7, table: "GPT", size: Some(d.size), ..Default::default() };
        let page = Partitions { listing: Some(Ok(Listing { elevated: true, used_letters: vec!['C', 'E'], disks: vec![d] })), shown: Some(7), ..Default::default() };
        let mut h = Harness::builder().with_size(size).build_ui_state(
            move |ui, p: &mut Partitions| {
                if std::mem::take(&mut first) {
                    egui_extras::install_image_loaders(ui.ctx());
                    theme::install(ui.ctx());
                }
                p.show(ui, &t, Some(&on));
            },
            page,
        );
        h.run_steps(3);
        h
    }
    /// While Windows is asked, a disk that nobody could read is not drawn as free space.
    #[test]
    fn a_disk_that_was_not_read_is_not_free() {
        for (table, free) in [("", false), ("GPT", true)] {
            let (t, on) = (I18n::new(Lang::Pt), Drive { number: 7, table, size: Some(900 * G), ..Default::default() });
            let mut page = Partitions { shown: Some(7), ..Default::default() };
            page.job.start(&egui::Context::default(), || {
                std::thread::sleep(std::time::Duration::from_secs(20));
                Err(String::new())
            });
            let mut first = true;
            let mut h = Harness::builder().with_size([960.0, 600.0]).build_ui_state(
                move |ui, p: &mut Partitions| {
                    if std::mem::take(&mut first) {
                        theme::install(ui.ctx());
                    }
                    p.show(ui, &t, Some(&on));
                },
                page,
            );
            h.run_steps(3);
            assert!(h.query_by_label_contains("Conferindo letras").is_some());
            assert_eq!(h.query_by_label_contains("Não alocado, 900 GB").is_some(), free, "{table}");
        }
    }
    #[test]
    fn choosing_shows_what_can_be_done() {
        let mut h = screen(disk(vec![part(1, MIB, 600 * G, Role::Basic)]));
        assert!(h.query_by_label("Formatar").is_none(), "nothing is chosen yet");
        h.get_by_label_contains("E:  Fotos").click();
        h.run_steps(3);
        h.get_by_label("Formatar").click();
        h.run_steps(3);
        h.get_by_label("Nome");
        h.get_by_label("Revisar antes de aplicar");
        // free space goes straight to a new partition, with the disk as it will be under it
        h.get_by_label_contains("Não alocado, 400 GB").click();
        h.run_steps(3);
        h.get_by_label("Vai ficar assim");
        assert!(h.query_by_label("Formatar").is_none());
        assert!(h.state().review.is_none(), "looking changes nothing");
    }
    #[test]
    fn a_disk_with_an_efi_partition_offers_nothing() {
        let mut efi = part(1, MIB, G, Role::Esp);
        (efi.letter, efi.label) = (None, String::new());
        let mut h = screen(disk(vec![efi, part(2, 2 * G, 600 * G, Role::Basic)]));
        for name in ["E:  Fotos", "Não alocado"] {
            h.get_all_by_label_contains(name).last().unwrap().click();
            h.run_steps(3);
            for what in ["Formatar", "Redimensionar", "Excluir", "Trocar letra", "Revisar antes de aplicar"] {
                assert!(h.query_by_label_contains(what).is_none(), "{name}: {what}");
            }
        }
    }
    /// The smallest window of DarkHub, everything there is to warn about, and still the buttons can be clicked.
    #[test]
    fn the_review_fits_in_the_smallest_window() {
        let d = disk(vec![part(1, MIB, 600 * G, Role::Basic)]);
        let mut h = screen_of(d.clone(), [960.0, 600.0]);
        let verdict = Verdict { blockers: vec![], warnings: vec!["format_erases", "power_loss", "letter_paths", "linux_partition", "bitlocker_delete", "logical_no_backup"], data_loss: true };
        h.state_mut().review = Some(Review { title: "Formatar E:".into(), at: Some(MIB), before: d.clone(), after: d, planning: Job::default(), plan: None, verdict: Some(verdict), error: None, typed: String::new(), ack: false, job: Job::default(), done: None });
        h.run_steps(5);
        for what in ["Executar no disco", "Fechar"] {
            let r = h.get_by_label(what).rect();
            assert!(r.top() >= 0.0 && r.bottom() <= 600.0, "{what} at {r:?}");
        }
    }
    /// A size that Windows does not format as FAT32 cannot even be chosen.
    #[test]
    fn fat32_stops_at_32_gb() {
        let mut h = screen(disk(vec![part(1, MIB, 600 * G, Role::Basic)]));
        h.get_by_label_contains("Não alocado, 400 GB").click();
        h.run_steps(3);
        assert!(h.state().mb > 32 << 10);
        h.get_by_label("FAT32").click();
        h.run_steps(3);
        assert_eq!(h.state().mb, 32 << 10);
    }
    #[test]
    fn the_map_is_in_the_order_of_the_disk() {
        let l = pieces(&disk(vec![part(1, MIB, 100 * G, Role::Basic), part(2, 300 * G, 100 * G, Role::Basic)]));
        assert_eq!(l.iter().map(|p| p.part.is_some()).collect::<Vec<_>>(), [true, false, true, false]);
        assert!(l.windows(2).all(|w| w[0].offset + w[0].size <= w[1].offset));
    }
    #[test]
    fn details_in_words() {
        let t = I18n::new(Lang::En);
        assert_eq!(detail(&t, "size:1048576, letter:1048576"), "A partition has another size (at 1.0 MB).\nA partition has another letter (at 1.0 MB).");
        assert!(detail(&t, "label").starts_with("The name is too long"));
        assert_eq!((detail(&t, "Access denied, really."), detail(&t, "")), ("Access denied, really.".into(), String::new()));
        assert!(error_words(&t, "bad_op", "label").starts_with("The name is too long"));
        assert!(error_words(&t, "failed", "Really.").ends_with(" Really."));
    }
}
