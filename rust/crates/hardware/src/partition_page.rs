//! Partitioning tab of Disk Studio: picks an operation, shows before and after, and asks for the disk name.
use crate::disk::{self, Slot};
use crate::disk_page::{Segment, fs_color, map_bar};
use crate::partition::*;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use eframe::egui::{self, RichText, Ui};

#[derive(Clone, Copy, PartialEq)]
enum Pick {
    Part(u32),
    Gap(u64),
}
#[derive(Clone, Copy, PartialEq, Default)]
enum Form {
    #[default]
    None,
    Format,
    Resize,
    Letter,
}

struct Review {
    plan: Option<Plan>,
    /// The operation reads the plan by value: what the window shows afterwards.
    name: String,
    before: Disk,
    after: Disk,
    verdict: Verdict,
    typed: String,
    ack: bool,
    job: Job<Outcome>,
    done: Option<Outcome>,
    title: String,
}

#[derive(Default)]
pub struct Partitions {
    listing: Option<Result<Listing, String>>,
    job: Job<Result<Listing, String>>,
    shown: Option<u32>,
    pick: Option<Pick>,
    form: Form,
    mb: String,
    fs: Option<Fs>,
    label: String,
    letter: Option<char>,
    full: bool,
    limits: Option<Result<(u64, u64), String>>,
    limits_job: Job<Result<(u64, u64), String>>,
    planning: Job<Result<Plan, (&'static str, String)>>,
    title: String,
    error: Option<(&'static str, String)>,
    review: Option<Review>,
    /// A change was made: the rest of the page reads the disk again.
    pub changed: bool,
}

fn segments(t: &I18n, d: &Disk) -> Vec<Segment> {
    let mut v: Vec<(u64, Segment)> = d.parts.iter().map(|p| {
        let fs = p.fs.clone().unwrap_or_else(|| role_name(t, p.role));
        let name = match p.letter {
            Some(l) => format!("{l}: {fs}"),
            None => fs.clone(),
        };
        (p.offset, Segment { id: p.number.map(u64::from), name, size: p.size, color: fs_color(if p.role == Role::Linux { "linux" } else { &fs }) })
    }).collect();
    v.extend(d.free.iter().map(|g| (g.offset, Segment { id: None, name: t.t("rescue.map.free").into(), size: g.size, color: P.panel })));
    v.sort_by_key(|s| s.0);
    v.into_iter().map(|s| s.1).collect()
}
fn role_name(t: &I18n, r: Role) -> String {
    t.t(&format!("rescue.part.role.{}", r.id())).into()
}
fn coded(t: &I18n, kind: &str, code: &str) -> String {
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

impl Partitions {
    pub fn forget(&mut self) {
        self.listing = None;
    }

    fn start_plan(&mut self, ctx: &egui::Context, title: String, disk: u32, op: Op) {
        self.title = title;
        self.error = None;
        self.planning.start(ctx, move || plan(&Windows, Req { disk, op }));
    }

    pub fn show(&mut self, ui: &mut Ui, t: &I18n, number: Option<u32>) {
        let ctx = ui.ctx().clone();
        let Some(number) = number else {
            ui::help(ui, t.t("rescue.part.image"));
            return;
        };
        if self.shown != Some(number) {
            (self.shown, self.pick, self.form, self.error) = (Some(number), None, Form::None, None);
        }
        if self.listing.is_none() && !self.job.running() {
            self.job.start(&ctx, || Windows.list());
        }
        if let Some(r) = self.job.poll() {
            self.listing = Some(r.unwrap_or_else(|_| Err(String::new())));
        }
        if let Some(r) = self.limits_job.poll() {
            self.limits = Some(r.unwrap_or_else(|_| Err(String::new())));
        }
        if let Some(r) = self.planning.poll() {
            match r.unwrap_or(Err(("failed", String::new()))) {
                Ok(p) => self.review = Some(Review { name: p.before.name.clone(), before: p.before.clone(), after: p.after.clone(), verdict: p.verdict.clone(), title: self.title.clone(), typed: String::new(), ack: false, job: Job::default(), done: None, plan: Some(p) }),
                Err(e) => self.error = Some(e),
            }
        }
        let Some(l) = &self.listing else {
            dh_core::ui::spinner(ui);
            return;
        };
        let l = match l {
            Ok(l) => l,
            Err(e) => {
                ui::notice(ui, P.bad, &format!("{} {e}", t.t("rescue.part.fail")));
                return;
            }
        };
        let used = l.used_letters.clone();
        let elevated = l.elevated;
        let Some(d) = l.disks.iter().find(|d| d.number == number).cloned() else {
            ui::help(ui, t.t("rescue.part.noDisk"));
            return;
        };
        ui::card(ui, |ui| {
            ui::section(ui, t.t("rescue.part.title"));
            let sel = match self.pick {
                Some(Pick::Part(n)) => Some(u64::from(n)),
                _ => None,
            };
            if let Some(n) = map_bar(ui, t, &segments(t, &d), sel) {
                (self.pick, self.form) = (Some(Pick::Part(n as u32)), Form::None);
            }
            ui.label(RichText::new(format!("{}  ·  {}  ·  {}  ·  {}", d.name, d.style, d.bus, t.bytes(d.size as f64))).font(theme::mono(11.5)).color(P.muted));
            if d.view_only() {
                ui.label(RichText::new(t.t("rescue.part.systemDisk")).color(P.warn));
            } else if !elevated {
                ui.label(RichText::new(t.t("rescue.part.notElevated")).color(P.warn));
                ui::admin_gate(ui, t, "disk-rescue");
            }
            if d.parts.is_empty() && d.free.is_empty() {
                ui::help(ui, t.t("rescue.part.empty"));
                return;
            }
            egui::Grid::new("parts").num_columns(7).spacing([20.0, 6.0]).striped(true).show(ui, |ui| {
                for h in ["#", t.t("rescue.part.letter"), t.t("rescue.type"), t.t("rescue.fs"), "BitLocker", t.t("rescue.size"), t.t("rescue.part.free")] {
                    ui.label(RichText::new(h).size(11.5).color(P.muted));
                }
                ui.end_row();
                let mut rows: Vec<(u64, Result<&Part, &Gap>)> = d.parts.iter().map(|p| (p.offset, Ok(p))).chain(d.free.iter().map(|g| (g.offset, Err(g)))).collect();
                rows.sort_by_key(|r| r.0);
                for (_, r) in rows {
                    let (pick, label) = match r {
                        Ok(p) => (p.number.map(Pick::Part), p.number.map_or("-".into(), |n| n.to_string())),
                        Err(g) => (Some(Pick::Gap(g.offset)), t.t("rescue.map.free").into()),
                    };
                    if dh_core::ui::pick(ui, self.pick == pick, label).clicked() {
                        (self.pick, self.form, self.error) = (pick, Form::None, None);
                        self.mb = if let Err(g) = r { (align(*g).size / MIB).to_string() } else { String::new() };
                        self.label.clear();
                        self.letter = None;
                    }
                    match r {
                        Ok(p) => {
                            ui.label(format!("{} {}", p.letter.map_or("-".into(), |l| format!("{l}:")), p.label));
                            let mut role = role_name(t, p.role);
                            if p.windows {
                                role += " · Windows";
                            }
                            if p.pagefile {
                                role += &format!(" · {}", t.t("rescue.part.pagefile"));
                            }
                            ui.label(RichText::new(role).color(P.soft));
                            ui.label(p.fs.as_deref().unwrap_or("-"));
                            ui.label(match p.bitlocker {
                                BitLocker::On => t.t("rescue.part.bl.on"),
                                BitLocker::Off => t.t("rescue.part.bl.off"),
                                BitLocker::Unknown => t.t("rescue.part.bl.unknown"),
                                BitLocker::NoVolume => "-",
                            });
                            ui.label(RichText::new(t.bytes(p.size as f64)).font(theme::mono(12.0)));
                            ui.label(RichText::new(p.free.map_or("-".into(), |f| t.bytes(f as f64))).font(theme::mono(12.0)));
                        }
                        Err(g) => {
                            for _ in 0..4 {
                                ui.label("");
                            }
                            ui.label(RichText::new(t.bytes(g.size as f64)).font(theme::mono(12.0)));
                            ui.label("");
                        }
                    }
                    ui.end_row();
                }
            });
        });
        if let Some((code, d)) = &self.error {
            let text = detail(t, d);
            // the general text for these says less than the detail
            ui::notice(ui, P.bad, &if *code == "bad_op" && text != *d { text } else { format!("{} {text}", coded(t, "err", code)) });
        }
        if !d.view_only() {
            self.actions(ui, t, &d, &used);
        }
        self.show_review(&ctx, t);
    }

    fn actions(&mut self, ui: &mut Ui, t: &I18n, d: &Disk, used: &[char]) {
        let ctx = ui.ctx().clone();
        let idle = !self.planning.running() && disk::busy_with().is_none();
        let review = t.t("rescue.part.review");
        if d.style == "RAW" && d.parts.is_empty() {
            ui::card(ui, |ui| {
                ui::section(ui, t.t("rescue.part.init.title"));
                ui::help(ui, t.t("rescue.part.init.help"));
                if ui::primary(ui, t.t("rescue.part.init.action"), idle).clicked() {
                    self.start_plan(&ctx, t.t("rescue.part.init.action").into(), d.number, Op::Init);
                }
            });
            return;
        }
        match self.pick {
            Some(Pick::Gap(o)) => {
                let Some(g) = d.free.iter().find(|g| g.offset == o).map(|g| align(*g)) else { return };
                ui::card(ui, |ui| {
                    ui::section(ui, t.t("rescue.part.op.create"));
                    let max = g.size / MIB;
                    self.size_field(ui, t, 16, max);
                    self.fs_fields(ui, t);
                    self.letter_field(ui, t, used, true);
                    let mb = self.mb.trim().parse().ok().filter(|m: &u64| (16..=max).contains(m));
                    if ui::primary(ui, review, idle && mb.is_some()).clicked() {
                        let op = Op::Create { offset: g.offset, size: mb.unwrap_or(0) * MIB, fs: self.fs.unwrap_or(Fs::Ntfs), label: self.label.clone(), letter: self.letter };
                        self.start_plan(&ctx, t.t("rescue.part.op.create").into(), d.number, op);
                    }
                });
            }
            Some(Pick::Part(number)) => {
                let Some(p) = d.parts.iter().find(|p| p.number == Some(number)) else { return };
                ui::card(ui, |ui| {
                    ui::section(ui, &format!("{} #{number} {}", t.t("rescue.part.selected"), p.letter.map_or(String::new(), |l| format!("({l}:)"))));
                    let was = self.form;
                    ui.horizontal_wrapped(|ui| {
                        for (f, k) in [(Form::Format, "format"), (Form::Resize, "resize"), (Form::Letter, "letter")] {
                            let label = format!("rescue.part.op.{k}");
                            if dh_core::ui::pick(ui, self.form == f, t.t(&label)).clicked() {
                                self.form = f;
                            }
                        }
                        if ui::danger(ui, t.t("rescue.part.op.delete"), idle).clicked() {
                            self.start_plan(&ctx, format!("{} #{number}", t.t("rescue.part.op.delete")), d.number, Op::Delete { part: number });
                        }
                    });
                    let fixed = if p.fs.as_deref() != Some("NTFS") { Some("resize_ntfs_only") } else { (p.bitlocker == BitLocker::On).then_some("bitlocker") };
                    if was != self.form {
                        self.mb = (p.size / MIB).to_string();
                        self.label = p.label.clone();
                        self.letter = ('D'..='Z').find(|l| !used.contains(l));
                        if self.form == Form::Resize && fixed.is_none() {
                            self.limits = None;
                            let disk = d.number;
                            self.limits_job.start(&ctx, move || Windows.limits_of(disk, number));
                        }
                    }
                    let op = match self.form {
                        Form::None => return,
                        Form::Format => {
                            self.fs_fields(ui, t);
                            dh_core::ui::check(ui, &mut self.full, t.t("rescue.part.fullFormat"));
                            Some(Op::Format { part: number, fs: self.fs.unwrap_or(Fs::Ntfs), label: self.label.clone(), full: self.full })
                        }
                        Form::Resize if fixed.is_some() => {
                            ui::notice(ui, P.warn, &coded(t, "block", fixed.unwrap_or_default()));
                            None
                        }
                        Form::Resize => match self.limits.clone() {
                            None => {
                                dh_core::ui::spinner(ui);
                                None
                            }
                            Some(Err(e)) => {
                                ui::notice(ui, P.bad, &format!("{} {e}", t.t("rescue.part.limitsFail")));
                                None
                            }
                            Some(Ok((min, max))) => {
                                let (min, max) = (min.div_ceil(MIB), max / MIB);
                                self.size_field(ui, t, min, max);
                                self.mb.trim().parse().ok().filter(|m| (min..=max).contains(m)).map(|m: u64| Op::Resize { part: number, size: m * MIB })
                            }
                        },
                        Form::Letter => {
                            self.letter_field(ui, t, used, false);
                            self.letter.map(|letter| Op::Letter { part: number, letter })
                        }
                    };
                    if ui::primary(ui, review, idle && op.is_some()).clicked() {
                        let k = match self.form { Form::Format => "format", Form::Resize => "resize", _ => "letter" };
                        if let Some(op) = op {
                            self.start_plan(&ctx, format!("{} #{number}", coded(t, "op", k)), d.number, op);
                        }
                    }
                });
            }
            None => {
                ui::help(ui, t.tx("Escolha uma partição ou um espaço livre na lista para ver o que dá para fazer.", "Pick a partition or free space in the list to see what can be done."));
            }
        }
    }

    fn size_field(&mut self, ui: &mut Ui, t: &I18n, min: u64, max: u64) {
        ui.horizontal(|ui| {
            let l = ui.label(format!("{}: {} - {}", t.t("rescue.part.sizeMb"), t.num(min as f64, 0), t.num(max as f64, 0)));
            ui.add(egui::TextEdit::singleline(&mut self.mb).desired_width(120.0).font(theme::mono(12.5))).labelled_by(l.id);
        });
    }
    fn fs_fields(&mut self, ui: &mut Ui, t: &I18n) {
        ui.horizontal(|ui| {
            let fs = self.fs.get_or_insert(Fs::Ntfs);
            ui.label(t.t("rescue.fs"));
            let r = dh_core::ui::combo("fs").selected_text(fs.name()).show_ui(ui, |ui| {
                for f in Fs::ALL {
                    dh_core::ui::choice(ui, fs, f, f.name());
                }
            }).response;
            crate::name(&r, egui::Role::ComboBox, t.t("rescue.fs"));
            let l = ui.label(t.t("rescue.part.label"));
            ui.add(egui::TextEdit::singleline(&mut self.label).char_limit(fs.max_label()).desired_width(180.0)).labelled_by(l.id);
        });
    }
    fn letter_field(&mut self, ui: &mut Ui, t: &I18n, used: &[char], auto: bool) {
        ui.horizontal(|ui| {
            ui.label(t.t(if auto { "rescue.part.letter" } else { "rescue.part.newLetter" }));
            let r = dh_core::ui::combo("letter").selected_text(self.letter.map_or(t.t("rescue.part.autoLetter").into(), |l| format!("{l}:"))).show_ui(ui, |ui| {
                if auto {
                    dh_core::ui::choice(ui, &mut self.letter, None, t.t("rescue.part.autoLetter"));
                }
                for l in ('D'..='Z').filter(|l| !used.contains(l)) {
                    dh_core::ui::choice(ui, &mut self.letter, Some(l), format!("{l}:"));
                }
            }).response;
            crate::name(&r, egui::Role::ComboBox, t.t("rescue.part.letter"));
        });
    }

    fn show_review(&mut self, ctx: &egui::Context, t: &I18n) {
        let Some(r) = &mut self.review else { return };
        if let Some(o) = r.job.poll() {
            r.done = Some(o.unwrap_or(Outcome { error: Some("failed"), ..Default::default() }));
        }
        let busy = r.job.running();
        let mut close = false;
        let m = ui::modal(ctx, egui::Id::unique("partition review")).show(ctx, |ui| {
            ui.set_width(640.0);
            ui::section(ui, &r.title);
            ui.label(&r.name);
            if r.done.as_ref().is_none_or(|d| d.untouched) && !busy {
                ui::help(ui, t.t("rescue.part.modal.sub"));
            }
            for (k, d) in [("rescue.part.modal.before", &r.before), ("rescue.part.modal.after", &r.after)] {
                ui::help(ui, t.t(k));
                map_bar(ui, t, &segments(t, d), None);
            }
            if !r.verdict.blockers.is_empty() {
                let mut text = t.t("rescue.part.modal.blocked").to_string();
                for b in &r.verdict.blockers {
                    text += &format!("\n{}", coded(t, "block", b));
                }
                ui::notice(ui, P.bad, &text);
            } else if r.done.is_none() {
                for w in &r.verdict.warnings {
                    ui.label(RichText::new(coded(t, "warn", w)).color(P.warn));
                }
                if r.verdict.data_loss {
                    ui.add_enabled(!busy, dh_core::ui::Check::new(&mut r.ack, t.t("rescue.part.modal.ack")));
                }
                let l = ui.label(format!("{} {}", t.t("rescue.part.modal.type"), r.name));
                ui.add_enabled(!busy, egui::TextEdit::singleline(&mut r.typed).desired_width(f32::INFINITY)).labelled_by(l.id);
                let ready = r.typed == r.name && (r.ack || !r.verdict.data_loss) && !busy;
                if ui::danger(ui, t.t("rescue.part.modal.apply"), ready).clicked() {
                    if let Some(p) = r.plan.take() {
                        let (typed, ack) = (r.typed.clone(), r.ack);
                        r.job.start(ctx, move || {
                            let Some(_slot) = Slot::take("partition") else {
                                return Outcome { error: Some("job_running"), untouched: true, ..Default::default() };
                            };
                            let _awake = disk::Awake::new();
                            apply(&Windows, p, &typed, ack)
                        });
                    }
                }
            }
            if busy {
                ui.label(RichText::new(t.t("rescue.part.modal.running")).color(P.warn));
                dh_core::ui::spinner(ui);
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
            close = ui::button(ui, t.t("rescue.close"), !busy).clicked();
        });
        if (close || m.should_close()) && !busy {
            let changed = r.done.is_some();
            self.review = None;
            if changed {
                (self.listing, self.pick, self.form, self.changed) = (None, None, Form::None, true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn details_in_words() {
        let t = I18n::new(dh_core::i18n::Lang::En);
        assert_eq!(detail(&t, "size:1048576, letter:1048576"), "A partition has another size (at 1.0 MB).\nA partition has another letter (at 1.0 MB).");
        assert!(detail(&t, "label").starts_with("The name is too long"));
        assert_eq!((detail(&t, "Access denied, really."), detail(&t, "")), ("Access denied, really.".into(), String::new()));
    }
}
