//! Save backup screen.
use crate::fsx::{self, Res};
use crate::saves::{self, Custom, Done, Match, Row, Settings};
use crate::say::{Say, fill, settle};
use dh_core::Cx;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use eframe::egui::{self, RichText, Ui};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

enum Did {
    Backup(String, Done),
    All { new: usize, same: usize, none: usize, failed: Vec<String> },
    Restored(usize, usize, usize),
    Removed,
}
enum Ask {
    Restore(Match, String, String),
    Delete(String, String, String),
}

#[derive(Default)]
pub struct Page {
    s: Option<Settings>,
    rows: Vec<Row>,
    known: usize,
    scan: Job<Res<(Vec<Row>, usize)>>,
    scanned: bool,
    force: bool,
    /// 0 nothing, 1 downloading, 2 reading the list.
    stage: Arc<AtomicU8>,
    work: Job<(Res<Did>, Option<Row>)>,
    folder: Job<Option<PathBuf>>,
    /// Folder being chosen: the backups' place, or the save folder of a game added by hand.
    root: bool,
    adding: String,
    ask: Option<Ask>,
    say: Say,
    /// Game the last action was about: its result shows there.
    at: Option<String>,
}

impl Page {
    fn scan(&mut self, ctx: &egui::Context, s: &Settings) {
        let (s, force, stage, c) = (s.clone(), std::mem::take(&mut self.force), self.stage.clone(), ctx.clone());
        self.scanned = true;
        self.scan.start(ctx, move || {
            let r = saves::scan(&s, force, &|reading| {
                stage.store(1 + reading as u8, Relaxed);
                c.request_repaint();
            });
            stage.store(0, Relaxed);
            r
        });
    }
    fn finish(&mut self, t: &I18n, r: Res<Did>) {
        match r {
            Err(e) => self.say.bad(t, &e),
            Ok(Did::Backup(g, Done::Nothing)) => self.say.warn(format!("{g}: {}", t.tx("nenhum save encontrado ainda. Jogue uma vez e tente de novo.", "no save found yet. Play once and try again."))),
            Ok(Did::Backup(g, Done::Same)) => self.say.ok(fill(t.t("saves.unchanged"), &[("g", &g)])),
            Ok(Did::Backup(g, Done::New { files, bytes, .. })) => self.say.ok(fill(t.t("saves.done"), &[("g", &g), ("n", &files.to_string()), ("s", &t.bytes(bytes))])),
            Ok(Did::All { new, same, none, failed }) => {
                let mut s = fill(t.t("saves.allDone"), &[("n", &(new + same + failed.len()).to_string()), ("b", &new.to_string()), ("u", &same.to_string()), ("f", &failed.len().to_string())]);
                if none > 0 {
                    s += &format!(" {none} {}", t.tx("ainda sem save.", "with no save yet."));
                }
                if failed.is_empty() {
                    self.say.ok(s);
                } else {
                    s += &format!("\n{}", failed.join("\n"));
                    self.say.warn(s);
                }
            }
            Ok(Did::Restored(n, skipped, out)) => {
                let mut s = fill(t.t("saves.restored"), &[("n", &n.to_string())]);
                if out > 0 {
                    s += &format!(" {out} {}", t.tx("criados depois desse backup saíram da pasta; estão na cópia \"antes de restaurar\".", "made after that backup were taken out of the folder; they are in the \"before restore\" copy."));
                }
                if skipped > 0 {
                    s += &format!(" {}", fill(t.t("saves.skippedN"), &[("n", &skipped.to_string())]));
                    self.say.warn(s);
                } else {
                    self.say.ok(s);
                }
            }
            Ok(Did::Removed) => self.say.ok(t.tx("Versão apagada.", "Version deleted.")),
        }
    }
    fn run(&mut self, ctx: &egui::Context, m: Match, s: &Settings, f: impl FnOnce(&Match, &Settings) -> Res<Did> + Send + 'static) {
        self.say.clear();
        self.at = Some(m.entry.name.clone());
        let s = s.clone();
        self.work.start(ctx, move || {
            let r = f(&m, &s);
            (r, Some(saves::row(m, &s)))
        });
    }
}

fn label(t: &I18n, l: &str) -> String {
    match l {
        "before-restore" => t.t("saves.beforeRestore").into(),
        "auto" => t.t("saves.auto").into(),
        l => l.into(),
    }
}

impl dh_core::Page for Page {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        ui::title(ui, t.t("nav.savebackup"), t.t("saves.subtitle"));
        let mut s = self.s.clone().unwrap_or_else(saves::load);
        let was = self.s.replace(s.clone());
        if !self.scanned && !self.scan.running() {
            self.scan(ui.ctx(), &s);
        }
        if let Some(r) = self.scan.poll() {
            match settle(r) {
                Ok((rows, n)) => (self.rows, self.known) = (rows, n),
                Err(e) => self.say.bad(t, &e),
            }
        }
        if let Some(r) = self.work.poll() {
            let (r, row) = r.map_or_else(|()| (settle(Err(())), None), |x| x);
            let all = matches!(r, Ok(Did::All { .. }));
            self.finish(t, r);
            if let Some(row) = row {
                if let Some(x) = self.rows.iter_mut().find(|x| x.m.entry.name == row.m.entry.name) {
                    *x = row;
                }
            }
            self.scanned &= !all;
        }
        if let Some(Ok(Some(p))) = self.folder.poll() {
            if self.root {
                let had = self.rows.iter().any(|r| !r.versions.is_empty());
                let old = std::mem::replace(&mut s.backup_root, p.display().to_string());
                if had && old != s.backup_root {
                    self.at = None;
                    self.say.ok(format!("{} {old}", t.tx("Os próximos backups vão para a pasta nova. Os antigos continuam em:", "New backups go to the new folder. The old ones are still in:")));
                }
                self.scanned = false;
            } else {
                let name = std::mem::take(&mut self.adding).trim().to_string();
                let path = p.display().to_string();
                match s.custom.iter_mut().find(|c| c.name.eq_ignore_ascii_case(&name)) {
                    Some(c) if c.paths.contains(&path) => {}
                    Some(c) => c.paths.push(path),
                    None => s.custom.push(Custom { name, paths: vec![path] }),
                }
                self.scanned = false;
            }
        }
        let there = self.at.as_ref().is_some_and(|n| self.rows.iter().any(|r| r.m.entry.name == *n));
        if !there {
            self.say.show(ui);
        }
        let busy = self.work.running() || self.scan.running() || self.folder.running();
        ui.horizontal_wrapped(|ui| {
            if ui::primary(ui, t.t("saves.backupAll"), !busy && self.rows.iter().any(|r| r.files > 0)).clicked() {
                let (list, s2): (Vec<Match>, _) = (self.rows.iter().filter(|r| r.files > 0 || !r.m.entry.registry.is_empty()).map(|r| r.m.clone()).collect(), s.clone());
                let lang = t.tx("pt", "en") == "pt";
                self.say.clear();
                self.at = None;
                self.work.start(ui.ctx(), move || {
                    let (mut new, mut same, mut none, mut failed) = (0, 0, 0, vec![]);
                    for m in list {
                        match saves::backup(&m, &s2, "") {
                            Ok(Done::Same) => same += 1,
                            Ok(Done::Nothing) => none += 1,
                            Ok(Done::New { .. }) => new += 1,
                            Err(e) => failed.push(format!("{}: {} {}", m.entry.name, if lang { e.pt } else { e.en }, e.detail)),
                        }
                    }
                    (Ok(Did::All { new, same, none, failed }), None)
                });
            }
            if ui::button(ui, t.t("saves.refresh"), !busy).clicked() {
                self.scanned = false;
            }
            if self.work.running() || self.scan.running() {
                dh_core::ui::spinner(ui);
                let text = match self.stage.load(Relaxed) {
                    1 => t.t("saves.downloading"),
                    2 => t.t("saves.indexing"),
                    _ => "",
                };
                ui::help(ui, text);
            }
        });
        ui.add_enabled_ui(!busy, |ui| {
            for i in 0..self.rows.len() {
                self.row(ui, t, i, &mut s);
            }
            if self.rows.is_empty() && !busy {
                ui::help(ui, t.t("saves.none"));
            }
            ui.add_space(6.0);
            ui::card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(t.t("saves.folder"));
                    ui.label(RichText::new(&s.backup_root).font(theme::mono(12.0)).color(P.soft));
                });
                ui.horizontal(|ui| {
                    if ui::button(ui, t.t("saves.change"), true).clicked() {
                        self.root = true;
                        self.folder.start(ui.ctx(), || rfd::FileDialog::new().pick_folder());
                    }
                    if ui::button(ui, t.t("saves.open"), Path::new(&s.backup_root).is_absolute()).clicked() {
                        let _ = std::fs::create_dir_all(&s.backup_root);
                        dh_core::sys::open_path(Path::new(&s.backup_root));
                    }
                    let l = ui.label(t.t("saves.keep"));
                    ui.add(egui::DragValue::new(&mut s.keep).range(1..=100)).labelled_by(l.id);
                    ui.label(t.t("saves.versions"));
                });
                dh_core::ui::check(ui, &mut s.auto_on_exit, t.t("saves.autoOnExit"));
                dh_core::ui::fold(t.t("saves.addCustom")).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let l = ui.label(t.t("saves.customName"));
                        ui.text_edit_singleline(&mut self.adding).labelled_by(l.id);
                        if ui::button(ui, t.t("dllinjector.browse"), !self.adding.trim().is_empty()).clicked() {
                            self.root = false;
                            self.folder.start(ui.ctx(), || rfd::FileDialog::new().pick_folder());
                        }
                    });
                });
            });
        });
        if self.known > 0 {
            ui::help(ui, &fill(t.t("saves.attribution"), &[("n", &t.num(self.known as f64, 0))]));
        }
        self.questions(ui, t, &s);
        if was.as_ref() != Some(&s) {
            if let Err(e) = dh_core::settings::save("saves", &s) {
                self.say.bad(t, &e.into());
            }
        }
        self.s = Some(s);
    }
}

impl Page {
    fn row(&mut self, ui: &mut Ui, t: &I18n, i: usize, s: &mut Settings) {
        let r = self.rows[i].clone();
        let name = r.m.entry.name.clone();
        let mut again = false;
        let own = s.custom.iter().any(|c| saves::same_game(&c.name, &name));
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&name).font(theme::semibold(14.0)).color(P.strong));
                if r.m.custom {
                    ui.label(RichText::new(t.t("saves.custom")).size(11.0).color(P.muted));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui::button(ui, t.t("saves.backup"), r.files > 0 || !r.m.entry.registry.is_empty()).clicked() {
                        self.run(ui.ctx(), r.m.clone(), s, |m, s| saves::backup(m, s, "").map(|d| Did::Backup(m.entry.name.clone(), d)));
                    }
                    if own && ui::button(ui, t.t("saves.removeCustom"), true).on_hover_text(t.tx("Só tira da lista. Saves e backups ficam onde estão.", "Only leaves the list. Saves and backups stay where they are.")).clicked() {
                        s.custom.retain(|c| !saves::same_game(&c.name, &name));
                        again = true;
                    }
                });
            });
            let mut parts = vec![if r.files == 0 { t.t("saves.noFiles").to_string() } else { fill(t.t("saves.filesSize"), &[("n", &t.num(r.files as f64, 0)), ("s", &t.bytes(r.bytes))]) }];
            if !r.m.entry.registry.is_empty() {
                parts.push(t.t("saves.registry").into());
            }
            parts.push(r.versions.first().map_or(t.t("saves.never").into(), |v| fill(t.t("saves.last"), &[("d", &fsx::when(t, v.info.at as i64))])));
            ui::help(ui, &parts.join(" · "));
            if self.at.as_ref() == Some(&name) {
                self.say.show(ui);
                if self.work.running() {
                    dh_core::ui::spinner(ui);
                }
            }
            if r.versions.is_empty() {
                return;
            }
            dh_core::ui::fold(format!("{} ({})", t.t("saves.versionsOf"), r.versions.len())).id_salt(("versions", &name)).show(ui, |ui| {
                for v in &r.versions {
                    ui.horizontal(|ui| {
                        let when = fsx::when(t, v.info.at as i64);
                        ui.label(RichText::new(&when).font(theme::mono(12.0)));
                        ui.label(RichText::new(fill(t.t("saves.filesSize"), &[("n", &v.info.files.len().to_string()), ("s", &t.bytes(v.info.bytes))])).color(P.muted));
                        ui.label(RichText::new(label(t, &v.info.label)).color(P.muted));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui::danger(ui, t.t("saves.delete"), true).clicked() {
                                self.ask = Some(Ask::Delete(name.clone(), v.id.clone(), when.clone()));
                            }
                            if ui::button(ui, t.t("saves.restore"), true).clicked() {
                                let mut places: Vec<String> = saves::targets(&r.m, &v.info, &saves::game_dir(s, &name).join(&v.id)).into_iter().filter_map(|x| Some(x.1?.parent()?.display().to_string())).collect();
                                places.sort();
                                places.dedup();
                                let more = places.len().saturating_sub(6);
                                places.truncate(6);
                                if more > 0 {
                                    places.push(format!("+{more}"));
                                }
                                let mut text = fill(t.t("saves.confirmRestore"), &[("n", &v.info.files.len().to_string()), ("d", &when), ("w", &places.join("\n"))]);
                                if r.m.custom {
                                    text += t.tx("\n\nFeche o jogo antes: este foi adicionado por você, e o DarkHub não sabe se ele está aberto.", "\n\nClose the game first: you added this one, and DarkHub cannot tell whether it is open.");
                                }
                                self.ask = Some(Ask::Restore(r.m.clone(), v.id.clone(), text));
                            }
                        });
                    });
                }
                if ui::button(ui, t.t("saves.openGame"), true).clicked() {
                    dh_core::sys::open_path(&saves::game_dir(s, &name));
                }
            });
        });
        if again {
            self.scanned = false;
        }
    }

    fn questions(&mut self, ui: &mut Ui, t: &I18n, s: &Settings) {
        let answer = match &self.ask {
            None => return,
            Some(Ask::Restore(_, _, text)) => ui::confirm(ui.ctx(), t, "save-restore", t.tx("Restaurar este backup?", "Restore this backup?"), text, t.t("saves.restore")),
            Some(Ask::Delete(_, _, when)) => ui::confirm(ui.ctx(), t, "save-delete", &fill(t.t("saves.confirmDelete"), &[("d", when)]), t.tx("Esta cópia é apagada de vez. Os saves do jogo não mudam.", "This copy is deleted for good. The game's saves do not change."), t.t("saves.delete")),
        };
        let Some(yes) = answer else { return };
        let ask = self.ask.take();
        if !yes {
            return;
        }
        match ask {
            Some(Ask::Restore(m, id, _)) => self.run(ui.ctx(), m, s, move |m, s| saves::restore(m, s, &id).map(|(n, k, o)| Did::Restored(n, k, o))),
            Some(Ask::Delete(name, id, _)) => {
                let Some(m) = self.rows.iter().find(|r| r.m.entry.name == name).map(|r| r.m.clone()) else { return };
                self.run(ui.ctx(), m, s, move |m, s| saves::remove(s, &m.entry.name, &id).map(|()| Did::Removed));
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsx::temp;
    use crate::testing::harness;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn backup_change_and_restore_on_the_screen() {
        let _one = crate::testing::ONE_BACKUP.lock().unwrap_or_else(|e| e.into_inner());
        let d = temp("saves-ui");
        let save = d.join("save");
        std::fs::create_dir_all(&save).unwrap();
        std::fs::write(save.join("a.sav"), b"one").unwrap();
        let s = Settings { backup_root: d.join("out").display().to_string(), imported: true, ..Default::default() };
        let m = Match { entry: saves::Entry { name: "Test Game".into(), files: vec![save.display().to_string().replace('\\', "/")], ..Default::default() }, custom: true, ..Default::default() };
        let p = Page { rows: vec![saves::row(m, &s)], s: Some(s), scanned: true, ..Default::default() };
        let mut h = harness(p);
        let wait = |h: &mut egui_kittest::Harness<Page>, f: &dyn Fn(&Page) -> bool| {
            for _ in 0..200 {
                h.step();
                if f(h.state()) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            panic!("never happened: {} versions, ask {}, {:?}", h.state().rows[0].versions.len(), h.state().ask.is_some(), h.state().say);
        };
        h.get_by_label("Fazer backup").click();
        wait(&mut h, &|p| p.rows[0].versions.len() == 1);
        std::fs::write(save.join("a.sav"), b"two").unwrap();
        h.get_by_label("Versões (1)").click();
        for _ in 0..30 {
            h.step();
        }
        h.get_by_label("Restaurar").click();
        wait(&mut h, &|p| p.ask.is_some());
        assert_eq!(std::fs::read(save.join("a.sav")).unwrap(), b"two"); // nothing before the answer
        h.step();
        h.get_all_by_label("Restaurar").last().unwrap().click();
        wait(&mut h, &|p| p.rows[0].versions.len() == 2);
        assert_eq!(std::fs::read(save.join("a.sav")).unwrap(), b"one");
        std::fs::remove_dir_all(d).unwrap();
    }
}
