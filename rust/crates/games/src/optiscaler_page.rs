//! OptiScaler screen: pick the game, pick the upscaler, apply with a backup, go back.
use crate::discover;
use crate::fsx::{self, Res};
use crate::library;
use crate::optiscaler::{self as opti, Analysis, Backup, Choice, Gpu};
use crate::say::{Say, fill, settle};
use dh_core::Cx;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use eframe::egui::{self, RichText, Ui};
use std::path::{Path, PathBuf};

type Seen = (Analysis, Vec<Backup>);
enum Ask {
    Apply,
    Restore(Option<String>),
    Delete(String),
}
enum Did {
    Applied,
    Restored(opti::Restored),
    Snapshot,
    Deleted,
    Updated(String),
}

#[derive(Default)]
pub struct Page {
    games: Option<Vec<(String, PathBuf)>>,
    list: Job<Vec<(String, PathBuf)>>,
    query: String,
    game: Option<(String, PathBuf)>,
    choice: Choice,
    /// Game and choice the analysis below is about.
    asked: Option<(PathBuf, Choice)>,
    look: Job<Res<Seen>>,
    seen: Option<Seen>,
    work: Job<Res<Did>>,
    file: Job<Option<PathBuf>>,
    version: Option<Option<String>>,
    latest: Job<Res<fsx::Asset>>,
    newer: Option<String>,
    ask: Option<Ask>,
    say: Say,
}

pub fn pick(ui: &mut Ui, label: &str, v: &mut String, items: &[(&str, &str)]) {
    ui.horizontal(|ui| {
        let l = ui.label(label);
        let now = items.iter().find(|i| i.0 == v.as_str()).map_or(v.as_str(), |i| i.1).to_string();
        dh_core::ui::combo(label).width(300.0).selected_text(now).show_ui(ui, |ui| {
            for (id, name) in items {
                dh_core::ui::choice(ui, v, id.to_string(), *name);
            }
        }).response.labelled_by(l.id);
    });
}

/// Fields shared with the library's game form.
pub fn choices(ui: &mut Ui, t: &I18n, c: &mut Choice) {
    pick(ui, t.t("library.optiscaler.upscaler"), &mut c.upscaler, &[
        ("auto", t.t("library.optiscaler.opt.auto")),
        ("fsr4", t.t("library.optiscaler.opt.fsr4")),
        ("fsr4_rdna3", t.t("library.optiscaler.opt.fsr4Rdna3")),
        ("fsr4_rdna2", t.t("library.optiscaler.opt.fsr4Rdna2")),
        ("fsr31", "AMD FSR 3.1"),
        ("fsr22", "AMD FSR 2.2"),
        ("xess", "Intel XeSS"),
        ("dlss", t.t("library.optiscaler.opt.dlss")),
    ]);
    pick(ui, t.t("optiscaler.fg"), &mut c.frame_gen, &[("off", t.t("optiscaler.fgOff")), ("fsrfg", t.t("optiscaler.fgFsr")), ("xefg", t.t("optiscaler.fgXe"))]);
    dh_core::ui::fold(t.tx("Avançado", "Advanced")).id_salt("opti-advanced").show(ui, |ui| {
        let auto = t.t("library.optiscaler.opt.auto");
        pick(ui, t.t("library.optiscaler.inputApi"), &mut c.input, &[("auto", auto), ("dlss", "DLSS"), ("fsr", "FSR"), ("xess", "XeSS")]);
        let mut l = vec![("auto", auto)];
        l.extend(opti::LOADERS.iter().map(|l| (*l, *l)));
        pick(ui, t.t("library.optiscaler.loader"), &mut c.loader, &l);
        dh_core::ui::check(ui, &mut c.agility, t.t("optiscaler.ui.agilityInject"));
        ui::help(ui, &fill(t.t("optiscaler.ui.agilityHelp"), &[("code", "0xc0000142")]));
    });
}

fn suggested(g: Gpu) -> &'static str {
    match g {
        Gpu::Rdna(2) => "fsr4_rdna2",
        Gpu::Rdna(3) => "fsr4_rdna3",
        Gpu::Rdna(4) => "fsr4",
        Gpu::Nvidia => "dlss",
        Gpu::Intel => "xess",
        _ => "fsr31",
    }
}

impl dh_core::Page for Page {
    /// Opens on a game, by name.
    fn open_tab(&mut self, game: &str) {
        self.query = game.into();
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        ui::title(ui, t.t("optiscaler.title"), t.t("optiscaler.ui.subtitle"));
        let card = cx.sensors.snapshot().main_gpu().map(|g| g.name.clone()).unwrap_or_default();
        let gpu = opti::gpu(&card);
        self.jobs(ui, t);
        self.say.show(ui);
        let busy = self.work.running();
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("OptiScaler").font(theme::semibold(14.0)).color(P.strong));
                ui.label(RichText::new(self.version.clone().flatten().unwrap_or_else(|| t.t("optiscaler.notDownloaded").into())).color(P.muted));
                if let Some(v) = &self.newer {
                    if ui::button(ui, &fill(t.t("optiscaler.updateTo"), &[("v", v)]), !busy).clicked() {
                        self.say.clear();
                        self.work.start(ui.ctx(), || opti::update().map(Did::Updated));
                    }
                } else if ui::button(ui, t.t("optiscaler.checkUpdate"), !self.latest.running() && !busy).clicked() {
                    self.latest.start(ui.ctx(), opti::latest);
                }
                if self.latest.running() {
                    dh_core::ui::spinner(ui);
                }
            });
        });
        ui.add_enabled_ui(!busy, |ui| self.pick_game(ui, t));
        let Some((name, exe)) = self.game.clone() else {
            if self.games.as_ref().is_some_and(|g| !g.is_empty()) {
                ui::help(ui, t.tx("Escolha um jogo na lista para ver o que dá para fazer nele. Nada muda até você confirmar.", "Choose a game from the list to see what can be done with it. Nothing changes until you confirm."));
            }
            return;
        };
        ui::section(ui, &name);
        ui::help(ui, &exe.display().to_string());
        if self.asked.as_ref().is_none_or(|a| a.0 != exe || a.1 != self.choice) && !self.look.running() && !busy {
            self.asked = Some((exe.clone(), self.choice.clone()));
            let c = self.choice.clone();
            self.look.start(ui.ctx(), move || {
                let a = opti::analyze(&exe, None, &c, gpu)?;
                let b = opti::backups(&a.target);
                Ok((a, b))
            });
        }
        let Some((a, backups)) = self.seen.clone() else {
            if self.look.running() {
                dh_core::ui::spinner(ui);
            }
            return;
        };
        ui.add_enabled_ui(!busy, |ui| {
            ui::card(ui, |ui| {
                ui.horizontal(|ui| {
                    let on = a.active();
                    let (text, color) = if a.broken { (t.tx("Instalação incompleta: ative de novo ou restaure o original", "Incomplete install: enable it again or restore the original"), P.warn) } else if on { (t.t("optiscaler.ui.optiActive"), P.ok) } else { (t.t("optiscaler.ui.cleanGame"), P.text) };
                    ui.label(RichText::new(text).font(theme::medium(13.0)).color(color));
                    if let Some(v) = a.installed.as_ref().and_then(|r| r.optiscaler.source_version.clone()) {
                        ui.label(RichText::new(v).color(P.muted));
                    }
                });
                let mut found: Vec<&str> = a.found.files.iter().map(|f| f.0).collect();
                found.sort();
                found.dedup();
                ui::facts(ui, "opti-facts", &[
                    (t.tx("Encontrado no jogo", "Found in the game").into(), if found.is_empty() { t.t("optiscaler.noDlls").into() } else { found.join(", ") }),
                    (t.tx("Entrada usada", "Input used").into(), a.input.to_uppercase()),
                    (t.t("library.optiscaler.loader").into(), a.loader.clone()),
                    (t.tx("Pasta", "Folder").into(), a.target.display().to_string()),
                ]);
                if let Some(ac) = &a.anticheat {
                    ui::notice(ui, P.bad, &format!("{} ({ac})", t.tx("Este jogo tem anti-cheat. Trocar arquivos dele pode banir sua conta: use só offline.", "This game has an anti-cheat. Changing its files can get your account banned: use it offline only.")));
                }
                for n in &a.notes {
                    ui::notice(ui, P.warn, &n.text(t));
                }
            });
            ui::card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t.t("optiscaler.ui.chooseMode")).font(theme::medium(13.0)));
                    let s = suggested(gpu);
                    if !card.is_empty() && self.choice.upscaler != s && ui::button(ui, &format!("{} {card}", t.tx("Usar o indicado para", "Use what suits")), true).clicked() {
                        self.choice.upscaler = s.into();
                    }
                });
                choices(ui, t, &mut self.choice);
                ui::help(ui, t.t("optiscaler.fgHelp"));
            });
            let ready = self.asked.as_ref().is_some_and(|x| x.1 == self.choice) && !self.look.running();
            ui.horizontal(|ui| {
                let again = opti::same(&a, &self.choice, self.version.clone().flatten().as_deref());
                if ui::primary(ui, t.t(if again { "optiscaler.ui.optiActive" } else { "optiscaler.applyBtn" }), ready && !again).clicked() {
                    self.ask = Some(Ask::Apply);
                }
                if ui::button(ui, t.t("optiscaler.ui.restoreOriginal"), ready && (a.active() || a.installed.is_some() || a.broken)).clicked() {
                    self.ask = Some(Ask::Restore(None));
                }
                if self.work.running() {
                    dh_core::ui::spinner(ui);
                }
            });
            dh_core::ui::fold(format!("{} ({})", t.t("optiscaler.ui.backupTitle"), backups.len())).id_salt("opti-backups").show(ui, |ui| {
                ui::help(ui, t.t("optiscaler.ui.autoProtHelp"));
                for b in &backups {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(fill(t.t("optiscaler.ui.filesSaved"), &[("id", &b.id), ("n", &b.files.to_string())])).font(theme::mono(12.0)));
                        if b.manual && ui::button(ui, t.t("saves.restore"), ready).clicked() {
                            self.ask = Some(Ask::Restore(Some(b.id.clone())));
                        }
                        if ui::danger(ui, t.t("saves.delete"), ready).clicked() {
                            self.ask = Some(Ask::Delete(b.id.clone()));
                        }
                    });
                }
                if ui::button(ui, t.t("optiscaler.ui.manualSnap"), ready).clicked() {
                    let d = a.target.clone();
                    self.work.start(ui.ctx(), move || opti::snapshot(&d).map(|_| Did::Snapshot));
                }
            });
        });
        self.questions(ui, t, &a, gpu);
    }
}

impl Page {
    fn jobs(&mut self, ui: &Ui, t: &I18n) {
        if self.version.is_none() {
            self.version = Some(None);
            // small text file, but still not on the frame that draws
            self.list.start(ui.ctx(), games);
        }
        if let Some(r) = self.list.poll() {
            let l = r.unwrap_or_default();
            if let Some((n, e)) = l.iter().find(|g| g.0 == self.query).cloned() {
                self.query.clear();
                self.select(n, e);
            }
            self.games = Some(l);
            self.version = Some(opti::version());
        }
        if let Some(r) = self.latest.poll() {
            match settle(r) {
                Ok(a) if Some(&a.tag) != self.version.clone().flatten().as_ref() => self.newer = Some(a.tag),
                Ok(a) => self.say.ok(format!("{}: {}", t.t("optiscaler.latest"), a.tag)),
                Err(e) => self.say.bad(t, &e),
            }
        }
        if let Some(r) = self.look.poll() {
            match settle(r) {
                Ok(s) => self.seen = Some(s),
                Err(e) => {
                    self.seen = None;
                    self.say.bad(t, &e);
                }
            }
        }
        if let Some(Ok(Some(p))) = self.file.poll() {
            self.select(p.file_stem().unwrap_or_default().to_string_lossy().into_owned(), p);
        }
        if let Some(r) = self.work.poll() {
            match settle(r) {
                Ok(Did::Applied) => self.say.ok(t.t("optiscaler.ui.status.applyOk")),
                Ok(Did::Restored(r)) if !r.lost.is_empty() => self.say.warn(format!("{} {}", t.tx("O OptiScaler saiu, mas a cópia destes arquivos do jogo não existe mais. Use \"Verificar arquivos\" na loja do jogo para recuperá-los:", "OptiScaler is out, but the copy of these game files no longer exists. Use \"Verify files\" in the game's store to get them back:"), r.lost.join(", "))),
                Ok(Did::Restored(r)) => self.say.ok(format!("{} {} {}, {} {}.", t.tx("Jogo de volta ao original:", "Game back to the original:"), r.back, t.tx("restaurados", "restored"), r.removed, t.tx("removidos", "removed"))),
                Ok(Did::Snapshot) => self.say.ok(t.t("optiscaler.ui.status.manualOk")),
                Ok(Did::Deleted) => self.say.ok(t.t("optiscaler.ui.status.deleteOk")),
                Ok(Did::Updated(v)) => {
                    self.newer = None;
                    self.say.ok(format!("OptiScaler {v} {}", t.tx("baixado e conferido.", "downloaded and checked.")));
                }
                Err(e) => self.say.bad(t, &e),
            }
            self.version = Some(opti::version());
            self.asked = None;
        }
    }
    fn select(&mut self, name: String, exe: PathBuf) {
        self.game = Some((name, exe));
        self.seen = None;
        self.say.clear();
    }
    fn pick_game(&mut self, ui: &mut Ui, t: &I18n) {
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.query).hint_text(t.t("optiscaler.ui.filterPlaceholder")).desired_width(260.0));
            if ui::button(ui, t.t("optiscaler.ui.otherExe"), !self.file.running()).clicked() {
                let title = t.t("optiscaler.ui.dialog.title").to_string();
                self.file.start(ui.ctx(), move || rfd::FileDialog::new().set_title(title).add_filter(".exe", &["exe"]).pick_file());
            }
            if self.list.running() {
                dh_core::ui::spinner(ui);
                ui::help(ui, t.t("optiscaler.ui.loadingGames"));
            }
        });
        let Some(l) = &self.games else { return };
        let q = self.query.trim().to_lowercase();
        let hits: Vec<_> = l.iter().filter(|g| q.is_empty() || g.0.to_lowercase().contains(&q)).cloned().collect();
        if hits.is_empty() {
            ui::help(ui, t.t(if l.is_empty() { "optiscaler.noGames" } else { "optiscaler.ui.noMatch" }));
        }
        let mut chosen = None;
        egui::ScrollArea::vertical().id_salt("opti-games").max_height(150.0).auto_shrink([false, true]).show(ui, |ui| {
            for g in &hits {
                if dh_core::ui::pick(ui, self.game.as_ref() == Some(g), &g.0).on_hover_text(g.1.display().to_string()).clicked() {
                    chosen = Some(g.clone());
                }
            }
        });
        if let Some((n, e)) = chosen {
            self.select(n, e);
        }
    }
    fn questions(&mut self, ui: &mut Ui, t: &I18n, a: &Analysis, gpu: Gpu) {
        let ctx = ui.ctx().clone();
        let answer = match &self.ask {
            None => return,
            Some(Ask::Apply) => {
                let mut text = format!("{}\n\n{}", t.t("optiscaler.confirmApplyBody"), a.target.display());
                if let Some(ac) = &a.anticheat {
                    text += &format!("\n\n{} ({ac})", t.tx("Atenção: este jogo tem anti-cheat. Você pode ser banido.", "Warning: this game has an anti-cheat. You can be banned."));
                }
                ui::confirm(&ctx, t, "opti-apply", t.t("optiscaler.confirmApplyTitle"), &text, t.t("optiscaler.applyBtn"))
            }
            Some(Ask::Restore(_)) => ui::confirm(&ctx, t, "opti-restore", t.t("optiscaler.ui.revertGame"), t.t("optiscaler.ui.restoreTitle2"), t.t("saves.restore")),
            Some(Ask::Delete(id)) => ui::confirm(&ctx, t, "opti-delete", t.t("optiscaler.confirmDeleteBackupTitle"), &format!("{}\n\n{id}", t.t("optiscaler.confirmDeleteBackupBody")), t.t("saves.delete")),
        };
        let Some(yes) = answer else { return };
        let ask = self.ask.take();
        if !yes {
            return;
        }
        self.say.clear();
        let (exe, dir, c) = (a.exe.clone(), a.target.clone(), self.choice.clone());
        self.work.start(&ctx, move || match ask {
            Some(Ask::Restore(id)) => opti::restore(&dir, id.as_deref()).map(Did::Restored),
            Some(Ask::Delete(id)) => opti::delete_backup(&dir, &id).map(|()| Did::Deleted),
            _ => opti::apply(&exe, Some(&dir), &c, gpu, false).map(|_| Did::Applied),
        });
    }
}

/// Programs of the library and of every store.
fn games() -> Vec<(String, PathBuf)> {
    let mut v: Vec<(String, PathBuf)> = library::all().games.into_iter().map(|g| (g.name, PathBuf::from(g.exe_path))).filter(|g| Path::new(&g.1).is_file()).collect();
    for f in discover::all() {
        if let Some(e) = f.exe.filter(|e| !v.iter().any(|x| fsx::key(&x.1) == fsx::key(e))) {
            v.push((f.name, e));
        }
    }
    v.sort_by_key(|g| g.0.to_lowercase());
    v
}
