//! Real time screen: background optimiser, folder protection, ClamAV, quarantine and what happened.
use crate::quarantine::{self, Item};
use crate::realtime::{Config, ENGINE, Event, Rule, defender, rule_name};
use crate::{Msg, Task, clam, feeds};
use dh_core::i18n::{I18n, Lang};
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, sys};
use eframe::egui::{self, RichText, Ui};
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;

#[derive(Clone, Copy, PartialEq, Default, Debug)]
enum Tab {
    #[default]
    Protection,
    Optimizer,
    Quarantine,
    Activity,
}

#[derive(Default)]
struct Facts {
    defender: Option<bool>,
    clam: bool,
    database: Option<i64>,
    /// Known bad files in the lists that are on.
    hashes: usize,
    items: Vec<Item>,
}

fn facts() -> Facts {
    Facts { defender: defender(), clam: clam::installed(), database: clam::database(), hashes: feeds::known(), items: quarantine::list(&quarantine::dir()) }
}

#[derive(Default)]
pub struct Page {
    tab: Tab,
    facts: Option<Facts>,
    facts_job: Job<Facts>,
    read_at: f64,
    clam: Task<Result<(), String>>,
    installing: bool,
    lists: Job<Result<(), String>>,
    ask_clam: bool,
    delete: Option<Item>,
    restore: Option<Item>,
    file: Job<Result<Option<PathBuf>, String>>,
    rule: String,
    close: bool,
    /// Program that a rule would close, waiting for a yes.
    ask_close: Option<String>,
    msg: Msg,
}

/// DarkHub is closing: nothing is left with a lower priority.
impl Drop for Page {
    fn drop(&mut self) {
        ENGINE.give_back();
    }
}

fn put(rules: &mut Vec<Rule>, name: String, action: &str) {
    match rules.iter_mut().find(|r| r.name.eq_ignore_ascii_case(&name)) {
        Some(r) => r.action = action.into(),
        None => rules.push(Rule { name, action: action.into() }),
    }
}

pub fn event_text(t: &I18n, e: &Event) -> String {
    e.vars.iter().fold(t.t(&format!("rt.ev.{}", e.kind)).to_string(), |s, (k, v)| s.replace(&format!("{{{k}}}"), v))
}

const SUGGESTED: [&str; 6] = ["OneDrive.exe", "ms-teams.exe", "Spotify.exe", "EpicGamesLauncher.exe", "PhoneExperienceHost.exe", "Widgets.exe"];

impl Page {
    fn edit(&mut self, t: &I18n, f: impl FnOnce(&mut Config)) {
        if let Err(e) = ENGINE.set(f) {
            self.msg = Some((false, format!("{} {e}", t.t("rt.failed"))));
        }
    }

    fn protection(&mut self, ui: &mut Ui, t: &I18n, c: &Config) {
        let p = &c.protection;
        let facts = self.facts.take(); // put back below: the closures need `self`
        let f = facts.as_ref();
        ui::card(ui, |ui| {
            let mut on = p.enabled;
            crate::row(ui, t.t("rt.prot.title"), t.tx("Confere programas, scripts e arquivos compactados que chegam nas pastas vigiadas, comparando com as listas de ameaças e com o ClamAV.", "Checks programs, scripts and archives that arrive in the watched folders against the threat lists and ClamAV."), |ui| {
                dh_core::ui::check(ui, &mut on, if p.enabled { t.tx("Ligada", "On") } else { t.tx("Desligada", "Off") });
            });
            if on != p.enabled {
                self.edit(t, |c| c.protection.enabled = on);
            }
            match f.and_then(|f| f.defender) {
                Some(true) => { ui::help(ui, t.t("rt.prot.defenderOn")); }
                Some(false) => ui::notice(ui, P.warn, t.t("rt.prot.defenderOff")),
                None => {}
            }
            if f.is_some_and(|f| f.hashes == 0 && !(p.clamav && f.clam && f.database.is_some())) {
                let text = if p.enabled { t.tx("Ligada, mas sem nada para comparar: nenhuma lista de ameaças está ativa e o ClamAV não está em uso. Assim ela não reconhece vírus.", "On, but with nothing to compare against: no threat list is active and ClamAV is not in use. Like this it does not recognise viruses.") } else { t.tx("Para reconhecer ameaças, a proteção precisa das listas de ameaças ou do ClamAV. Nenhum dos dois está ativo.", "To recognise threats, protection needs the threat lists or ClamAV. Neither is active.") };
                ui::notice(ui, P.warn, text);
                ui.horizontal(|ui| {
                    if ui::button(ui, t.tx("Ativar as listas de ameaças", "Turn on the threat lists"), !self.lists.running()).on_hover_text(t.tx("Baixa listas públicas de arquivos perigosos. Nada do seu PC é enviado.", "Downloads public lists of dangerous files. Nothing from your PC is sent.")).clicked() {
                        self.lists.start(ui.ctx(), feeds::use_hashes);
                    }
                    if self.lists.running() {
                        dh_core::ui::spinner(ui);
                    }
                });
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 32.0;
                ui::stat(ui, t.t("rt.prot.scanned"), &ENGINE.count.scanned.load(Relaxed).to_string(), P.strong);
                let n = ENGINE.count.detections.load(Relaxed);
                ui::stat(ui, t.t("rt.prot.detections"), &n.to_string(), if n > 0 { P.bad } else { P.strong });
                ui::stat(ui, t.t("rt.prot.hashes"), &f.map_or("--".into(), |f| f.hashes.to_string()), P.strong);
                ui::stat(ui, t.t("rt.prot.quarantine"), &f.map_or("--".into(), |f| f.items.len().to_string()), P.strong);
            });
            let problem = ENGINE.problem.lock().map(|p| p.clone()).unwrap_or_default();
            if !problem.is_empty() {
                ui::notice(ui, P.warn, &problem);
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui::primary(ui, t.t("rt.prot.scanNow"), true).clicked() {
                if let Some(l) = rfd::FileDialog::new().pick_files() {
                    ENGINE.check(l);
                    self.msg = Some((true, t.t("rt.prot.scanQueued").into()));
                    self.tab = Tab::Activity;
                }
            }
            if ui::button(ui, t.t("rt.prot.addFolder"), p.folders.len() < 12).clicked() {
                if let Some(d) = rfd::FileDialog::new().pick_folder().map(|d| d.display().to_string()) {
                    self.edit(t, |c| if !c.protection.folders.iter().any(|f| f.eq_ignore_ascii_case(&d)) { c.protection.folders.push(d) });
                }
            }
        });
        ui::section(ui, t.t("rt.prot.folders"));
        for d in &p.folders {
            crate::row(ui, d, "", |ui| {
                if ui::button(ui, t.t("rt.remove"), true).clicked() {
                    self.edit(t, |c| c.protection.folders.retain(|f| f != d));
                }
            });
        }
        let mut auto = p.auto_quarantine;
        if dh_core::ui::check(ui, &mut auto, t.t("rt.prot.autoQuarantine")).changed() {
            self.edit(t, |c| c.protection.auto_quarantine = auto);
        }
        let mut max = p.max_file_mb;
        ui.horizontal(|ui| {
            let l = ui.label(t.tx("Conferir arquivos de até", "Check files up to"));
            let r = ui.add(egui::DragValue::new(&mut max).range(10..=2048).suffix(" MB")).labelled_by(l.id);
            if (r.lost_focus() || r.drag_stopped()) && max != p.max_file_mb || r.changed() && !r.dragged() && !r.has_focus() {
                self.edit(t, |c| c.protection.max_file_mb = max);
            }
        });
        ui.add_space(8.0);
        ui::card(ui, |ui| {
            let (have, db) = f.map_or((false, None), |f| (f.clam, f.database));
            let text = if !have { t.t("rt.clam.notInstalled").into() } else { db.map_or(t.t("rt.clam.noDb").to_string(), |d| t.t("rt.clam.ready").replace("{h}", &((crate::now() - d) / 3_600_000).to_string())) };
            let busy = self.clam.running() || ENGINE.setup.load(Relaxed);
            let mut on = p.clamav;
            crate::row(ui, t.t("rt.clam.title"), &text, |ui| {
                if have && db.is_some() {
                    dh_core::ui::check(ui, &mut on, t.tx("Usar", "Use"));
                }
                if have && ui::button(ui, t.t("rt.clam.update"), !busy).clicked() {
                    self.setup_clam(ui.ctx(), t.lang, false);
                }
                if !have && f.is_some() && ui::button(ui, t.t("rt.clam.install"), !busy && sys::elevated()).clicked() {
                    self.ask_clam = true;
                }
            });
            if on != p.clamav {
                self.edit(t, |c| c.protection.clamav = on);
            }
            if !have && f.is_some() {
                ui::admin_gate(ui, t, "realtime");
            }
            if self.clam.running() {
                self.clam.progress(ui, t.t("rt.clam.installing"));
            }
        });
        self.facts = facts;
        if self.ask_clam {
            let text = t.tx("O DarkHub baixa o ClamAV 1.5.4 (cerca de 120 MB) do GitHub oficial da Cisco Talos, confere o SHA-256, instala e baixa as assinaturas.", "DarkHub downloads ClamAV 1.5.4 (about 120 MB) from Cisco Talos' official GitHub, checks its SHA-256, installs it and downloads the signatures.");
            if let Some(yes) = ui::confirm(ui.ctx(), t, "clam-ask", t.t("rt.clam.install"), text, t.t("rt.clam.install")) {
                self.ask_clam = false;
                if yes {
                    self.setup_clam(ui.ctx(), t.lang, true);
                }
            }
        }
    }

    fn setup_clam(&mut self, ctx: &egui::Context, lang: Lang, install: bool) {
        if ENGINE.setup.swap(true, Relaxed) {
            return;
        }
        self.msg = None;
        self.installing = install;
        let t = I18n::new(lang);
        self.clam.start(ctx, move |l| {
            let r = (|| {
                if install {
                    let o = clam::install(&l.stop, &mut |s| l.line(s))?;
                    if !o.good() {
                        return Err(crate::setup_page::result_text(&t, &o).0);
                    }
                }
                clam::update(&l.stop, |s| l.line(s))
            })();
            ENGINE.setup.store(false, Relaxed);
            r
        });
    }

    fn optimizer(&mut self, ui: &mut Ui, cx: &Cx, c: &Config) {
        let t = cx.t;
        let o = &c.optimizer;
        ui::card(ui, |ui| {
            let mut on = o.enabled;
            crate::row(ui, t.t("rt.opt.title"), t.tx("Age sozinho enquanto o DarkHub estiver aberto. Ao desligar, os programas voltam à prioridade que tinham.", "Works by itself while DarkHub is open. When you turn it off, programs go back to the priority they had."), |ui| {
                dh_core::ui::check(ui, &mut on, if o.enabled { t.tx("Ligado", "On") } else { t.tx("Desligado", "Off") });
            });
            if on != o.enabled {
                self.edit(t, |c| c.optimizer.enabled = on);
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 32.0;
                let n = &ENGINE.count;
                ui::stat(ui, t.t("rt.opt.available"), &cx.sensors.snapshot().ram_pct().map_or("--".into(), |p| format!("{}%", t.num(100.0 - f64::from(p), 0))), P.strong);
                ui::stat(ui, t.t("rt.opt.trims"), &n.trims.load(Relaxed).to_string(), P.strong);
                ui::stat(ui, t.t("rt.opt.freed"), &t.bytes(n.freed.load(Relaxed) as f64), P.strong);
                ui::stat(ui, t.t("rt.opt.rules"), &n.rules.load(Relaxed).to_string(), P.strong);
            });
        });
        let mut n = o.clone();
        dh_core::ui::check(ui, &mut n.smart, t.t("rt.opt.smart"));
        ui::help(ui, t.t("rt.opt.smartHelp"));
        dh_core::ui::check(ui, &mut n.memory, t.t("rt.opt.memory"));
        dh_core::ui::fold(t.tx("Opções avançadas", "Advanced options")).show(ui, |ui| {
            egui::Grid::new("rt-adv").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                for (k, v, r, s) in [("rt.opt.threshold", &mut n.memory_threshold_pct, 5..=40, "%"), ("rt.opt.minProcess", &mut n.min_process_mb, 50..=2000, " MB"), ("rt.opt.cooldown", &mut n.cooldown_min, 2..=120, " min")] {
                    let l = ui.label(t.t(k));
                    ui.add(egui::DragValue::new(v).range(r).suffix(s)).labelled_by(l.id);
                    ui.end_row();
                }
            });
        });
        ui.add_space(8.0);
        ui::section(ui, t.t("rt.rules.title"));
        let mut gone = None;
        for (i, r) in n.rules.iter_mut().enumerate() {
            let mut close = r.action == "close";
            crate::row(ui, &r.name, "", |ui| {
                if ui::button(ui, t.t("rt.remove"), true).clicked() {
                    gone = Some(i);
                }
                dh_core::ui::choice(ui, &mut close, true, t.t("rt.rules.close"));
                dh_core::ui::choice(ui, &mut close, false, t.t("rt.rules.lower"));
            });
            if close && r.action != "close" {
                self.ask_close = Some(r.name.clone());
            } else if !close {
                r.action = "lower".into();
            }
        }
        if let Some(i) = gone {
            n.rules.remove(i);
        }
        let ok = rule_name(&self.rule);
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.rule).hint_text(t.t("rt.rules.placeholder")).desired_width(280.0));
            dh_core::ui::choice(ui, &mut self.close, false, t.t("rt.rules.lower"));
            dh_core::ui::choice(ui, &mut self.close, true, t.t("rt.rules.close"));
            if ui::button(ui, t.t("rt.add"), ok.is_some() && n.rules.len() < 64).clicked() {
                if let Some(name) = ok.clone() {
                    if self.close {
                        self.ask_close = Some(name);
                    } else {
                        put(&mut n.rules, name, "lower");
                        self.rule.clear();
                    }
                }
            }
        });
        if !self.rule.trim().is_empty() && ok.is_none() {
            ui::help(ui, t.tx("Este nome não pode ser usado: é parte do Windows, do DarkHub ou tem caracteres inválidos.", "This name cannot be used: it is part of Windows, of DarkHub, or has invalid characters."));
        }
        if self.close {
            ui::help(ui, t.tx("Fechar encerra o programa sem salvar nada, toda vez que ele abrir.", "Close ends the program without saving anything, every time it opens."));
        }
        ui.horizontal_wrapped(|ui| {
            let free: Vec<&str> = SUGGESTED.into_iter().filter(|s| !n.rules.iter().any(|r| r.name.eq_ignore_ascii_case(s))).collect();
            for s in free {
                if ui::button(ui, &format!("+ {}", s.trim_end_matches(".exe")), true).clicked() {
                    put(&mut n.rules, s.to_string(), "lower");
                }
            }
        });
        if !o.enabled && !n.rules.is_empty() {
            ui::help(ui, t.tx("As regras só valem com o otimizador ligado.", "The rules only apply while the optimiser is on."));
        }
        if let Some(name) = self.ask_close.clone() {
            let text = t.tx("O DarkHub vai encerrar este programa sempre que ele estiver aberto, sem salvar nada. Trabalho não salvo se perde.", "DarkHub will end this program whenever it is open, without saving anything. Unsaved work is lost.");
            if let Some(yes) = ui::confirm(ui.ctx(), t, "rt-close", &format!("{} {name}?", t.t("rt.rules.close")), text, t.t("rt.rules.close")) {
                self.ask_close = None;
                if yes {
                    put(&mut n.rules, name, "close");
                    self.rule.clear();
                    self.close = false;
                }
            }
        }
        let changed = serde_json::to_value(&n).ok() != serde_json::to_value(o).ok();
        // while dragging a number, wait until it is let go
        if changed && !ui.ctx().egui_is_using_pointer() {
            self.edit(t, |c| c.optimizer = n);
        }
    }

    fn quarantine(&mut self, ui: &mut Ui, t: &I18n) {
        ui::help(ui, t.tx("Arquivos isolados ficam embaralhados: nada consegue abri-los. Restaurar devolve o arquivo original e o marca como confiável.", "Isolated files are scrambled: nothing can open them. Restoring brings the original file back and marks it as trusted."));
        let Some(items) = self.facts.as_ref().map(|f| f.items.clone()) else {
            dh_core::ui::spinner(ui);
            return;
        };
        if items.is_empty() {
            ui::help(ui, t.t("rt.q.empty"));
        }
        let busy = self.file.running();
        for i in items {
            ui::card(ui, |ui| {
                crate::row(ui, &i.detection, &format!("{}\n{} · {} · {}", i.original_path, crate::when(i.at), t.bytes(i.size as f64), i.engine), |ui| {
                    if ui::button(ui, t.t("rt.q.delete"), !busy).clicked() {
                        self.delete = Some(i.clone());
                    }
                    if ui::button(ui, t.t("rt.q.restore"), !busy).clicked() {
                        self.restore = Some(i.clone());
                    }
                });
            });
        }
        let trusted = ENGINE.config().protection;
        if !trusted.allow_hashes.is_empty() {
            dh_core::ui::fold(format!("{} ({})", t.tx("Arquivos confiáveis", "Trusted files"), trusted.allow_hashes.len())).show(ui, |ui| {
                ui::help(ui, t.tx("Estes arquivos nunca são isolados. Remova para que voltem a ser conferidos.", "These files are never isolated. Remove one to have it checked again."));
                for h in &trusted.allow_hashes {
                    crate::row(ui, trusted.trusted_names.get(h).unwrap_or(h), &format!("SHA-256 {h}"), |ui| {
                        if ui::button(ui, t.t("rt.remove"), true).clicked() {
                            if let Err(e) = ENGINE.distrust(h) {
                                self.msg = Some((false, e));
                            }
                        }
                    });
                }
            });
        }
        if let Some(i) = self.restore.clone() {
            let text = format!("{}\n\n{} {}.", i.original_path, t.tx("Este arquivo foi reconhecido como", "This file was recognised as"), i.detection) + t.tx(" Restaure só se tiver certeza de que é seguro: ele volta para a pasta de origem e não será mais isolado.", " Restore it only if you are sure it is safe: it goes back to its folder and will not be isolated again.");
            if let Some(yes) = ui::confirm(ui.ctx(), t, "q-restore", t.t("rt.q.restore"), &text, t.t("rt.q.restore")) {
                self.restore = None;
                if yes {
                    self.file.start(ui.ctx(), move || {
                        // trusted first, or the watcher would isolate it again
                        let new = ENGINE.trust(&i.sha256, &i.original_path)?;
                        let r = quarantine::restore(&quarantine::dir(), &i).map(Some);
                        if r.is_err() && new {
                            ENGINE.distrust(&i.sha256)?;
                        }
                        r
                    });
                }
            }
        }
        if let Some(i) = self.delete.clone() {
            let text = format!("{}\n\n{}", i.original_path, t.tx("O arquivo é apagado de vez e não vai para a Lixeira.", "The file is deleted for good and does not go to the Recycle Bin."));
            if let Some(yes) = ui::confirm(ui.ctx(), t, "q-delete", t.t("rt.q.confirmDelete"), &text, t.t("rt.q.delete")) {
                self.delete = None;
                if yes {
                    self.file.start(ui.ctx(), move || quarantine::delete(&quarantine::dir(), &i).map(|()| None));
                }
            }
        }
    }

    fn activity(&mut self, ui: &mut Ui, t: &I18n) {
        let l: Vec<Event> = ENGINE.log.lock().map(|l| l.iter().cloned().collect()).unwrap_or_default();
        if l.is_empty() {
            ui::help(ui, t.t("rt.log.empty"));
        }
        for e in l {
            crate::row(ui, &event_text(t, &e), "", |ui| {
                ui.label(RichText::new(crate::when(e.at)).font(theme::mono(11.5)).color(P.muted));
                let path = e.vars.iter().find(|v| v.0 == "f").map(|v| v.1.clone());
                if let Some(p) = path.filter(|_| e.kind == "detected") {
                    if ui::button(ui, t.tx("Isolar", "Isolate"), !self.file.running()).clicked() {
                        let d = e.vars.iter().find(|v| v.0 == "d").map(|v| v.1.clone()).unwrap_or_default();
                        self.file.start(ui.ctx(), move || quarantine::add(&quarantine::dir(), std::path::Path::new(&p), "DarkHub", &d).map(|_| {
                            ENGINE.isolated(&p);
                            None
                        }));
                    }
                }
                if e.bad() {
                    ui::icon(ui, "ShieldAlert", 14.0, P.bad);
                }
            });
            ui.add_space(2.0);
        }
    }
}

impl dh_core::Page for Page {
    fn start(&mut self, ctx: &egui::Context) {
        ENGINE.start(ctx);
    }

    fn open_tab(&mut self, t: &str) {
        self.tab = match t {
            "optimizer" => Tab::Optimizer,
            "quarantine" => Tab::Quarantine,
            "activity" => Tab::Activity,
            _ => Tab::Protection,
        };
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let now = ui.input(|i| i.time);
        if (self.facts.is_none() || now - self.read_at > 5.0) && !self.facts_job.running() {
            self.read_at = now;
            self.facts_job.start(ui.ctx(), facts);
        }
        if let Some(Ok(f)) = self.facts_job.poll() {
            self.facts = Some(f);
        }
        if let Some(r) = self.lists.poll() {
            self.read_at = f64::NEG_INFINITY;
            self.msg = Some(match r.unwrap_or_else(|()| Err(String::new())) {
                Ok(()) => (true, t.tx("Listas de ameaças ativas.", "Threat lists are active.").into()),
                Err(e) => (false, format!("{} {}", t.tx("As listas não foram baixadas.", "The lists were not downloaded."), crate::explain(t, &e))),
            });
        }
        if let Some(r) = self.file.poll() {
            self.msg = Some(match r {
                Ok(Ok(Some(p))) => (true, format!("{} {}", t.t("rt.q.restored"), p.display())),
                Ok(Ok(None)) => (true, t.tx("Pronto.", "Done.").into()),
                Ok(Err(e)) => (false, format!("{} {}", t.t("rt.failed"), crate::explain(t, &e))),
                Err(()) => (false, t.t("rt.failed").into()),
            });
            self.read_at = f64::NEG_INFINITY;
        }
        if let Some(r) = self.clam.poll() {
            self.read_at = f64::NEG_INFINITY;
            match r {
                Ok(Ok(())) if self.installing => {
                    self.msg = Some((true, t.t("rt.clam.installed").into()));
                    self.edit(t, |c| c.protection.clamav = true);
                }
                Ok(Ok(())) => self.msg = Some((true, t.t("rt.clam.updated").into())),
                Ok(Err(e)) => self.msg = Some((false, t.t(if self.installing { "rt.ev.clamFail" } else { "rt.ev.clamStale" }).replace("{e}", &crate::explain(t, &e)))),
                Err(()) => {
                    ENGINE.setup.store(false, Relaxed);
                    self.msg = Some((false, t.t("rt.failed").into()));
                }
            }
        }
        let c = ENGINE.config();
        ui::title(ui, t.t("rt.title"), t.t("rt.subtitle"));
        let n = self.facts.as_ref().map_or(0, |f| f.items.len());
        let q = if n > 0 { format!("{} ({n})", t.t("rt.q.title")) } else { t.t("rt.q.title").into() };
        ui::tabs(ui, &mut self.tab, &[(Tab::Protection, t.tx("Proteção", "Protection")), (Tab::Optimizer, t.tx("Otimizador", "Optimiser")), (Tab::Quarantine, &q), (Tab::Activity, t.t("rt.log.title"))]);
        crate::message(ui, &self.msg);
        match self.tab {
            Tab::Protection => self.protection(ui, t, &c),
            Tab::Optimizer => self.optimizer(ui, cx, &c),
            Tab::Quarantine => self.quarantine(ui, t),
            Tab::Activity => self.activity(ui, t),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_event_has_words() {
        for l in [Lang::Pt, Lang::En] {
            let t = I18n::new(l);
            for k in ["trim", "lowered", "closed", "quarantined", "detected", "clamFail", "clamStale", "scanNoLists", "scanTrusted", "scanClean", "scanHashOnly", "scanSkipped"] {
                let e = Event { at: 0, kind: k.into(), vars: ["mb", "n", "pct", "name", "d", "f", "e"].map(|v| (v.to_string(), "x".to_string())).to_vec() };
                let s = event_text(&t, &e);
                assert!(!s.starts_with("rt.") && !s.contains('{'), "{s}");
            }
        }
    }
}
