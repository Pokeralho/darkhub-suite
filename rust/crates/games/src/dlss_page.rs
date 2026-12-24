//! DLSS Manager screen.
use crate::dlss::{self, Dll};
use crate::fsx::{self, Res};
use crate::say::{Say, fill, settle};
use crate::discover;
use dh_core::Cx;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use eframe::egui::{self, RichText, Ui};
use std::path::PathBuf;

#[derive(Clone, Default)]
struct Row {
    name: String,
    dir: PathBuf,
    dlls: Vec<Dll>,
    anticheat: Option<String>,
    old: Option<PathBuf>,
}
fn row(name: String, dir: PathBuf) -> Row {
    let (dlls, anticheat) = dlss::scan(&dir);
    Row { old: dlss::old_install(&dir), name, dir, dlls, anticheat }
}
struct All {
    rows: Vec<Row>,
    latest: Res<(String, String)>,
    autopilot: Option<(String, PathBuf)>,
    release: Res<fsx::Asset>,
}
enum Did {
    Updated(String, usize),
    All(usize, Vec<String>),
    Restored(String, usize, usize),
    Removed(Vec<String>),
    Installed,
    Opened,
}

#[derive(Default)]
pub struct Page {
    tab: u8,
    started: bool,
    all: Option<All>,
    scan: Job<All>,
    work: Job<(Res<Did>, Vec<Row>)>,
    folder: Job<Option<Row>>,
    ask: Option<usize>,
    say: Say,
    /// Game the last action was about: its result shows there.
    at: Option<PathBuf>,
}

impl dh_core::Page for Page {
    fn open_tab(&mut self, id: &str) {
        self.tab = (id == "autopilot") as u8;
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        ui::title(ui, t.t("dlss.title"), t.t("dlss.subtitle"));
        if !self.started {
            self.started = true;
            self.scan(ui.ctx());
        }
        if let Some(r) = self.scan.poll() {
            self.all = r.ok();
        }
        if let Some(r) = self.work.poll() {
            let (r, rows) = r.unwrap_or_else(|()| (settle(Err(())), vec![]));
            match r {
                Err(e) => self.say.bad(t, &e),
                Ok(Did::Updated(n, 0)) => self.say.ok(format!("{n}: {}", t.t("dlss.current"))),
                Ok(Did::Updated(n, _)) => self.say.ok(fill(t.t("dlss.updated"), &[("name", &n)])),
                Ok(Did::All(n, f)) if f.is_empty() => self.say.ok(format!("{} ({n})", t.t("dlss.allUpdated"))),
                Ok(Did::All(_, f)) => self.say.warn(f.join("\n")),
                Ok(Did::Restored(n, _, 0)) => self.say.ok(fill(t.t("dlss.restored"), &[("name", &n)])),
                Ok(Did::Restored(n, back, _)) => self.say.ok(format!("{n}: {}{}", t.tx("uma atualização do jogo já trouxe arquivos próprios, que ficaram.", "an update of the game already brought its own files, which stayed."), if back > 0 { t.tx(" Os outros voltaram ao original.", " The others are back to the original.") } else { "" })),
                Ok(Did::Removed(gone)) if !gone.is_empty() => self.say.warn(format!("{} {}", t.tx("Removido, mas a cópia destes arquivos do jogo não existe mais. Use \"Verificar arquivos\" na loja do jogo:", "Removed, but the copy of these game files no longer exists. Use \"Verify files\" in the game's store:"), gone.join(", "))),
                Ok(Did::Removed(_)) => self.say.ok(t.t("dlss.legacyRemoved")),
                Ok(Did::Installed) => self.say.ok(t.t("dlss5.installed")),
                Ok(Did::Opened) => self.say.clear(),
            }
            if let Some(a) = &mut self.all {
                for r in rows {
                    if let Some(x) = a.rows.iter_mut().find(|x| x.dir == r.dir) {
                        *x = r;
                    }
                }
                a.autopilot = dlss::autopilot();
            }
        }
        if let Some(Ok(Some(r))) = self.folder.poll() {
            if r.dlls.is_empty() && r.old.is_none() {
                self.say.warn(t.t("dlss.noneInFolder"));
            } else if let Some(a) = &mut self.all {
                let mut l: Vec<PathBuf> = dh_core::settings::load("dlss-folders");
                if !l.contains(&r.dir) {
                    l.push(r.dir.clone());
                    if let Err(e) = dh_core::settings::save("dlss-folders", &l) {
                        self.say.bad(t, &e.into());
                    }
                }
                a.rows.retain(|x| x.dir != r.dir);
                a.rows.insert(0, r);
            }
        }
        let mut tab = self.tab;
        ui::tabs(ui, &mut tab, &[(0, t.t("dlss.updater")), (1, "DLSS 5")]);
        if std::mem::replace(&mut self.tab, tab) != tab {
            self.say.clear();
        }
        let there = tab == 0 && self.at.as_ref().is_some_and(|d| self.all.iter().flat_map(|a| &a.rows).any(|r| r.dir == *d));
        if !there {
            self.say.show(ui);
        }
        if self.scan.running() {
            dh_core::ui::spinner(ui);
        }
        if tab == 0 { self.updater(ui, cx) } else { self.autopilot(ui, cx) }
    }
}

impl Page {
    fn scan(&mut self, ctx: &egui::Context) {
        self.scan.start(ctx, || All {
            rows: {
                let mut l: Vec<(String, PathBuf)> = discover::known().into_iter().map(|f| (f.name, f.dir)).collect();
                for d in dh_core::settings::load::<Vec<PathBuf>>("dlss-folders") {
                    if d.is_dir() && !l.iter().any(|x| fsx::key(&x.1) == fsx::key(&d)) {
                        l.push((d.file_name().unwrap_or_default().to_string_lossy().into_owned(), d));
                    }
                }
                l.into_iter().map(|(n, d)| row(n, d)).filter(|r| !r.dlls.is_empty() || r.old.is_some()).collect()
            },
            latest: dlss::latest(),
            autopilot: dlss::autopilot(),
            release: dlss::autopilot_latest(),
        });
    }
    fn on(&mut self, ctx: &egui::Context, r: &Row, f: impl FnOnce(&Row) -> Res<Did> + Send + 'static) {
        self.say.clear();
        self.at = Some(r.dir.clone());
        let r = r.clone();
        self.work.start(ctx, move || {
            let d = f(&r);
            (d, vec![row(r.name, r.dir)])
        });
    }
    fn updater(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let card = cx.sensors.snapshot().main_gpu().map(|g| g.name.clone()).unwrap_or_default();
        let idle = !self.work.running() && !self.scan.running() && !self.folder.running();
        let (rows, latest) = match &self.all {
            Some(a) => {
                if let Err(e) = &a.latest {
                    ui::notice(ui, P.warn, &e.text(t));
                }
                (a.rows.clone(), a.latest.as_ref().ok().map(|l| l.1.clone()))
            }
            None => (vec![], None),
        };
        ui::help(ui, &fill(t.t("dlss.updaterDesc"), &[("v", latest.as_deref().unwrap_or("--"))]));
        if !card.is_empty() && dlss::tier(&card) == 0 {
            ui::notice(ui, P.warn, &format!("{} {card}", t.tx("O DLSS só funciona em placas NVIDIA RTX. Atualizar aqui não muda nada nesta placa:", "DLSS only works on NVIDIA RTX cards. Updating here changes nothing on this card:")));
        }
        ui::notice(ui, P.warn, t.t("dlss5.anticheat"));
        let behind = |r: &Row| latest.as_ref().is_some_and(|l| r.dlls.iter().any(|d| d.behind(l)));
        let todo: Vec<Row> = rows.iter().filter(|r| behind(r) && r.anticheat.is_none()).cloned().collect();
        ui.horizontal(|ui| {
            if ui::primary(ui, &fill(t.t("dlss.updateAll"), &[("n", &todo.len().to_string())]), idle && !todo.is_empty()).clicked() {
                self.say.clear();
                self.at = None;
                let pt = t.tx("pt", "en") == "pt";
                self.work.start(ui.ctx(), move || {
                    let (mut n, mut bad) = (0, vec![]);
                    for r in &todo {
                        match dlss::update(&r.dir, false) {
                            Ok(_) => n += 1,
                            Err(e) => bad.push(format!("{}: {} {}", r.name, if pt { e.pt } else { e.en }, e.detail)),
                        }
                    }
                    (Ok(Did::All(n, bad)), todo.into_iter().map(|r| row(r.name, r.dir)).collect())
                });
            }
            if ui::button(ui, t.t("saves.refresh"), idle).clicked() {
                self.scan(ui.ctx());
            }
            if ui::button(ui, t.t("dlss.addFolder"), idle && self.all.is_some()).clicked() {
                self.folder.start(ui.ctx(), || rfd::FileDialog::new().pick_folder().filter(|d| d.parent().is_some()).map(|d| row(d.file_name().unwrap_or_default().to_string_lossy().into_owned(), d)));
            }
            if self.work.running() {
                dh_core::ui::spinner(ui);
            }
        });
        if rows.is_empty() && idle {
            ui::help(ui, t.t("dlss.noGames"));
        }
        for (i, r) in rows.iter().enumerate() {
            ui::card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&r.name).font(theme::semibold(14.0)).color(P.strong)).on_hover_text(r.dir.display().to_string());
                    if let Some(a) = &r.anticheat {
                        ui.label(RichText::new(format!("anti-cheat: {a}")).size(12.0).color(P.warn)).on_hover_text(t.t("dlss.anticheatTip"));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if r.dlls.iter().any(|d| d.kept) && ui::button(ui, t.t("dlss.restore"), idle).clicked() {
                            self.on(ui.ctx(), r, |r| dlss::restore(&r.dir).map(|(n, k)| Did::Restored(r.name.clone(), n, k)));
                        }
                        if behind(r) && ui::button(ui, t.t("dlss.update"), idle).clicked() {
                            if r.anticheat.is_some() {
                                self.ask = Some(i);
                            } else {
                                self.on(ui.ctx(), r, |r| dlss::update(&r.dir, false).map(|n| Did::Updated(r.name.clone(), n)));
                            }
                        }
                    });
                });
                if self.at.as_ref() == Some(&r.dir) {
                    self.say.show(ui);
                    if self.work.running() {
                        dh_core::ui::spinner(ui);
                    }
                }
                for d in &r.dlls {
                    ui.horizontal(|ui| {
                        ui.label(d.kind);
                        ui.label(RichText::new(d.version.as_deref().unwrap_or("--")).font(theme::mono(12.0)).color(P.text));
                        let (s, c) = match &latest {
                            _ if !d.x64 => (t.tx("32 bits, não atualizável", "32-bit, cannot be updated").to_string(), P.muted),
                            _ if d.first() => (t.tx("DLSS 1: este jogo não aceita versões mais novas", "DLSS 1: this game does not accept newer versions").to_string(), P.muted),
                            Some(l) if d.behind(l) => (format!("{} {l}", t.tx("disponível:", "available:")), P.warn),
                            Some(_) if d.version.is_some() => (t.t("dlss.current").to_string(), P.ok),
                            _ => (String::new(), P.muted),
                        };
                        ui.label(RichText::new(s).size(12.0).color(c));
                    }).response.on_hover_text(d.file.display().to_string());
                }
                if let Some(o) = r.old.clone() {
                    ui::notice(ui, P.warn, t.t("dlss.legacyDesc"));
                    if ui::danger(ui, t.t("dlss.legacyRemove"), idle).clicked() {
                        self.on(ui.ctx(), r, move |_| dlss::old_remove(&o).map(Did::Removed));
                    }
                }
            });
        }
        if let Some(r) = self.ask.and_then(|i| rows.get(i)) {
            let text = format!("{}\n\n{}", t.t("dlss5.anticheat"), r.name);
            if let Some(yes) = ui::confirm(ui.ctx(), t, "dlss-force", t.t("dlss.updateAnyway"), &text, t.t("dlss.updateAnyway")) {
                self.ask = None;
                if yes {
                    self.on(ui.ctx(), r, |r| dlss::update(&r.dir, true).map(|n| Did::Updated(r.name.clone(), n)));
                }
            }
        }
    }
    fn autopilot(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let card = cx.sensors.snapshot().main_gpu().map(|g| g.name.clone()).unwrap_or_default();
        let tier = dlss::tier(&card);
        ui::card(ui, |ui| {
            ui.label(t.t("dlss5.desc"));
            ui::facts(ui, "dlss5", &[(t.t("dlss5.gpu").into(), if card.is_empty() { "--".into() } else { card.clone() })]);
            if !card.is_empty() {
                let (k, c) = [("none", P.warn), ("heavy", P.warn), ("moderate", P.text), ("full", P.ok)][tier as usize];
                ui::notice(ui, c, t.t(&format!("dlss5.tier.{k}")));
                ui::help(ui, t.t("dlss5.tier.estimate"));
            }
            ui::notice(ui, P.warn, t.t("dlss5.anticheat"));
            ui::help(ui, t.tx("Programa da comunidade (Kizzuwatnaa/DLSS5-Autopilot), baixado do GitHub e conferido pelo SHA-256 publicado. Não é feito pelo DarkHub.", "Community program (Kizzuwatnaa/DLSS5-Autopilot), downloaded from GitHub and checked against its published SHA-256. Not made by DarkHub."));
            let Some(a) = &self.all else { return };
            if let Some((v, _)) = &a.autopilot {
                ui.label(fill(t.t("dlss5.version"), &[("v", v)]));
            }
            let idle = !self.work.running();
            let (have, new) = (a.autopilot.as_ref().map(|x| x.0.clone()), a.release.as_ref().ok().map(|r| (r.tag.clone(), r.page.clone())));
            if let Err(e) = &a.release {
                ui::notice(ui, P.warn, &e.text(t));
            }
            let up = dh_core::sys::elevated();
            if up && have.is_some() {
                ui::notice(ui, P.warn, t.tx("O Autopilot só abre com o DarkHub sem administrador. Feche o DarkHub e abra-o normalmente.", "Autopilot only opens while DarkHub is not administrator. Close DarkHub and open it normally."));
            }
            ui.horizontal(|ui| {
                if have.is_some() && ui::primary(ui, t.t("dlss5.open"), idle && !up).clicked() {
                    self.work.start(ui.ctx(), || (dlss::autopilot_open().map(|()| Did::Opened), vec![]));
                }
                if let Some((tag, page)) = &new {
                    if have.as_ref() != Some(tag) {
                        let key = if have.is_some() { "dlss5.update" } else { "dlss5.install" };
                        let text = fill(t.t(key), &[("v", tag)]);
                        if (if have.is_some() || tier == 0 { ui::button(ui, &text, idle) } else { ui::primary(ui, &text, idle) }).clicked() {
                            self.say.clear();
                            self.work.start(ui.ctx(), || (dlss::autopilot_install().map(|_| Did::Installed), vec![]));
                        }
                    }
                    if ui::button(ui, t.t("dlss5.notes"), page.starts_with("https://github.com/")).clicked() {
                        dh_core::sys::open_url(page);
                    }
                }
                if !idle {
                    dh_core::ui::spinner(ui);
                }
            });
        });
    }
}
