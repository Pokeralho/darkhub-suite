//! Post-install screen: programs in bulk, this PC's parts with their drivers, and lost Windows components.
use crate::restore::{self, State};
use crate::setup::{self, Card, PRESETS};
use crate::winget::{self, Outcome};
use crate::{Msg, Task, activity};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, sys};
use eframe::egui::{self, Color32, RichText, Ui};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Default, Debug)]
enum Tab {
    #[default]
    Apps,
    Drivers,
    Components,
}

/// Name of the item and whether it needs a restart, or why it failed.
type Restored = Vec<(&'static str, Result<bool, String>)>;

#[derive(Default)]
pub struct Page {
    tab: Tab,
    search: String,
    picked: BTreeSet<&'static str>,
    results: HashMap<&'static str, Outcome>,
    install: Task<Vec<(&'static str, Outcome)>>,
    ask_install: bool,
    /// The program being installed and since when.
    now: Arc<Mutex<Option<(&'static str, Instant)>>>,
    /// Cuts the installer that is running.
    cut: Arc<AtomicBool>,
    ask_cut: bool,
    parts: Option<Result<Vec<Card>, String>>,
    parts_job: Job<Result<Vec<Card>, String>>,
    states: Option<Result<HashMap<&'static str, State>, String>>,
    states_job: Job<Result<HashMap<&'static str, State>, String>>,
    restoring: Task<Restored>,
    done: HashMap<&'static str, Result<bool, String>>,
    ask_restore: Vec<&'static str>,
    iso: Option<PathBuf>,
    msg: Msg,
}

pub fn result_text(t: &I18n, o: &Outcome) -> (String, Color32) {
    let s = |pt, en| t.tx(pt, en).to_string();
    match o {
        Outcome::Ok => (s("Instalado agora", "Installed now"), P.ok),
        Outcome::Installed => (s("Já estava instalado e em dia", "Already installed and up to date"), P.ok),
        Outcome::Reboot => (s("Instalado; reinicie o PC para concluir", "Installed; restart the PC to finish"), P.warn),
        Outcome::RebootFirst => (s("Reinicie o PC e tente de novo", "Restart the PC and try again"), P.warn),
        Outcome::Hash => (s("O arquivo do fabricante mudou e ainda não confere com o catálogo do winget. Tente em alguns dias.", "The publisher's file changed and does not match winget's catalogue yet. Try again in a few days."), P.bad),
        Outcome::Store => (s("A Microsoft Store não respondeu", "Microsoft Store did not answer"), P.bad),
        Outcome::NotFound => (s("Não está mais no catálogo do winget", "No longer in winget's catalogue"), P.bad),
        Outcome::Cancelled => (s("Cancelado", "Cancelled"), P.muted),
        Outcome::Known(pt, en) => (s(pt, en), P.bad),
        Outcome::Failed(e) => (format!("{} {}", s("Falhou:", "Failed:"), crate::explain(t, e)), P.bad),
    }
}

fn describe(t: &I18n, a: &'static setup::App) -> String {
    let k = format!("app.desc.{}", a.id);
    let d = t.t(&k);
    if d == k { a.desc.clone() } else { d.to_string() }
}

fn category(t: &I18n, c: &'static setup::Category) -> String {
    let k = if c.key.contains('.') { c.key.clone() } else { format!("setuphub.cat.{}", c.key) };
    let n = t.t(&k);
    if n == k { c.name.clone() } else { n.to_string() }
}

fn links(ui: &mut Ui, l: &[(&str, &str)]) {
    for (n, u) in l {
        if ui.link(RichText::new(*n).size(12.5)).on_hover_text(*u).clicked() {
            sys::open_url(u);
        }
    }
}

impl Page {
    fn apps(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let busy = self.install.running();
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(t.t("setuphub.presets")).color(P.muted));
            for (k, ids) in PRESETS {
                if ui::button(ui, t.t(&format!("setuphub.preset.{k}")), !busy).clicked() {
                    self.picked.extend(ids);
                }
            }
            if ui::button(ui, t.tx("+ Para este PC", "+ For this PC"), !busy).on_hover_text(t.tx("Bibliotecas e drivers que combinam com a sua placa de vídeo e o seu processador.", "Libraries and drivers that suit your graphics card and processor.")).clicked() {
                let s = cx.sensors.snapshot();
                let g: Vec<&str> = s.gpus.iter().map(|g| g.name.as_str()).collect();
                self.picked.extend(setup::recommended(&g.join(" "), &s.cpu_name));
            }
            if !self.picked.is_empty() && ui::button(ui, t.t("setuphub.deselectAll"), !busy).clicked() {
                self.picked.clear();
            }
        });
        ui.horizontal(|ui| {
            let n = self.picked.len();
            if ui::primary(ui, &format!("{} ({n})", t.t("setuphub.installSelected")), n > 0 && !busy).clicked() {
                self.ask_install = true;
            }
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text(t.t("setuphub.searchPlaceholder")).desired_width(f32::INFINITY));
        });
        if busy {
            let now = *self.now.lock().unwrap_or_else(|p| p.into_inner());
            let what = now.map_or(t.t("setuphub.installing").to_string(), |(id, at)| {
                let (name, m) = (setup::app(id).map_or(id, |a| &a.name), at.elapsed().as_secs() / 60);
                format!("{} {name} · {}", t.t("setuphub.installing"), if m == 0 { t.tx("há menos de 1 min", "less than 1 min").to_string() } else { t.tx("há {n} min", "{n} min").replace("{n}", &m.to_string()) })
            });
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(5));
            self.install.progress(ui, &what);
            ui.horizontal(|ui| {
                let stopping = self.install.live.as_ref().is_some_and(|l| l.stop.load(Relaxed));
                if ui::button(ui, t.tx("Parar depois deste", "Stop after this one"), !stopping).clicked() {
                    self.install.stop();
                }
                if ui::button(ui, t.tx("Interromper agora...", "Interrupt now..."), !self.cut.load(Relaxed)).clicked() {
                    self.ask_cut = true;
                }
            });
            if now.is_some_and(|n| n.1.elapsed().as_secs() >= 20 * 60) {
                ui::help(ui, t.tx("Programas grandes podem passar muito tempo instalando sem mostrar progresso. Se você sabe que este é pequeno, ele pode estar travado.", "Large programs can take a long time to install without showing progress. If you know this one is small, it may be stuck."));
            }
            if self.ask_cut && let Some(yes) = ui::confirm(ui.ctx(), t, "setup-cut", t.tx("Interromper a instalação?", "Interrupt the installation?"), t.tx("O instalador que está rodando é encerrado no meio, e o programa pode ficar incompleto. Os próximos da lista não são instalados.", "The installer that is running is ended midway, and the program may be left incomplete. The next ones on the list are not installed."), t.tx("Interromper", "Interrupt")) {
                self.ask_cut = false;
                if yes {
                    self.install.stop();
                    self.cut.store(true, Relaxed);
                }
            }
        } else {
            self.ask_cut = false;
        }
        crate::message(ui, &self.msg);
        if self.install.live.is_some() {
            dh_core::ui::fold(t.tx("Registro da instalação", "Installation log")).show(ui, |ui| self.install.log(ui, "setup-log", 200.0));
        }
        ui.add_space(6.0);
        let q = self.search.trim().to_lowercase();
        if q.is_empty() && !busy {
            crate::ours::card(ui, t);
            ui.add_space(6.0);
        }
        let mut any = false;
        for c in setup::CATALOG.iter() {
            let name = category(t, c);
            let l: Vec<_> = c.apps.iter().filter(|a| q.is_empty() || [&a.name, &a.id, &name, &describe(t, a)].iter().any(|s| s.to_lowercase().contains(&q))).collect();
            if l.is_empty() {
                continue;
            }
            any = true;
            let on = l.iter().filter(|a| self.picked.contains(a.id.as_str())).count();
            let head = if on > 0 { format!("{name} ({on}/{})", l.len()) } else { format!("{name} ({})", l.len()) };
            dh_core::ui::fold(RichText::new(head).font(theme::medium(13.5)).color(P.strong)).id_salt(&c.key).open((!q.is_empty()).then_some(true)).show(ui, |ui| {
                for a in l {
                    ui.horizontal(|ui| {
                        let mut on = self.picked.contains(a.id.as_str());
                        if ui.add_enabled(!busy, dh_core::ui::Check::new(&mut on, "")).on_hover_text(&a.name).changed() {
                            if on { self.picked.insert(&a.id) } else { self.picked.remove(a.id.as_str()) };
                        }
                        let result = self.results.get(a.id.as_str()).map(|o| result_text(t, o));
                        crate::row(ui, &a.name, &describe(t, a), |ui| match result {
                            Some((s, c)) => { ui.label(RichText::new(s).size(12.0).color(c)); }
                            None => { ui.label(RichText::new(&a.id).font(theme::mono(11.0)).color(P.faint)); }
                        });
                    });
                    ui.add_space(2.0);
                }
            });
        }
        if !any {
            ui::help(ui, t.tx("Nenhum programa com esse nome.", "No program with that name."));
        }
        if self.ask_install {
            let names: Vec<&str> = self.picked.iter().filter_map(|id| setup::app(id)).map(|a| a.name.as_str()).collect();
            let text = format!("{}\n\n{}", names.join(", "), t.tx("Cada programa é baixado do fabricante pelo winget, conferido e instalado em silêncio, com os termos dele aceitos por você. O Windows pode pedir permissão em alguns.", "Each program is downloaded from its publisher by winget, checked and installed silently, with its terms accepted by you. Windows may ask for permission in some of them."));
            if let Some(yes) = ui::confirm(ui.ctx(), t, "setup-install", &t.t("setuphub.appsSelected").replace("{n}", &names.len().to_string()), &text, t.tx("Instalar", "Install")) {
                self.ask_install = false;
                if yes {
                    self.msg = None;
                    let ids: Vec<&'static str> = self.picked.iter().copied().collect();
                    self.cut = Arc::default();
                    let (now, cut) = (self.now.clone(), self.cut.clone());
                    self.install.start(ui.ctx(), move |l| {
                        let mut out = vec![];
                        for (i, id) in ids.iter().enumerate() {
                            if l.stop.load(Relaxed) {
                                out.push((*id, Outcome::Cancelled));
                                continue;
                            }
                            l.part(Some(i as f32 / ids.len() as f32));
                            l.line(format!("[{}/{}] {id}", i + 1, ids.len()));
                            *now.lock().unwrap_or_else(|p| p.into_inner()) = Some((*id, Instant::now()));
                            // an installer cut in the middle leaves a broken program: only the button that says so does it
                            out.push((*id, winget::install(id, &cut, &mut |s| l.line(s))));
                        }
                        *now.lock().unwrap_or_else(|p| p.into_inner()) = None;
                        out
                    });
                }
            }
        }
    }

    fn installed(&mut self, t: &I18n, r: Result<Vec<(&'static str, Outcome)>, ()>) {
        let Ok(l) = r else {
            self.msg = Some((false, crate::explain(t, "")));
            return;
        };
        let name = |id: &str| setup::app(id).map_or(id.to_string(), |a| a.name.clone());
        let bad: Vec<String> = l.iter().filter(|x| !x.1.good()).map(|x| name(x.0)).collect();
        let again: Vec<String> = l.iter().filter(|x| matches!(x.1, Outcome::Reboot | Outcome::RebootFirst)).map(|x| name(x.0)).collect();
        let good = l.len() - bad.len();
        let mut s = if bad.is_empty() { t.t("setuphub.log.done").to_string() } else { t.t("setuphub.log.partial").replace("{ok}", &good.to_string()).replace("{total}", &l.len().to_string()).replace("{list}", &bad.join(", ")) };
        if !again.is_empty() {
            s += " ";
            s += &t.t("setuphub.log.reboot").replace("{list}", &again.join(", "));
        }
        if good > 0 {
            activity::add(t.t("setuphub.installation"), &l.iter().filter(|x| x.1.good()).map(|x| name(x.0)).collect::<Vec<_>>().join(", "));
        }
        self.msg = Some((bad.is_empty(), s));
        for (id, o) in l {
            if o.good() {
                self.picked.remove(id); // what failed stays picked, ready to try again
            }
            self.results.insert(id, o);
        }
    }

    fn drivers(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        if self.parts.is_none() && !self.parts_job.running() {
            self.parts_job.start(ui.ctx(), setup::parts);
        }
        if let Some(r) = self.parts_job.poll() {
            self.parts = Some(r.unwrap_or_else(|()| Err(String::new())));
        }
        ui::card(ui, |ui| {
            crate::row(ui, t.t("nav.driver"), t.tx("Mostra os drivers instalados e procura versões mais novas.", "Shows the installed drivers and looks for newer versions."), |ui| {
                if ui::primary(ui, t.tx("Abrir", "Open"), true).clicked() {
                    *cx.go = Some("driver");
                }
            });
        });
        ui.add_space(4.0);
        let s = cx.sensors.snapshot();
        let mut l = vec![Card { icon: "Cpu", kind: ("Processador", "Processor"), name: s.cpu_name.clone(), detail: s.cores_physical.map_or(String::new(), |n| format!("{n} {}", t.tx("núcleos", "cores"))), links: setup::cpu_links(&s.cpu_name) }];
        l.extend(s.gpus.iter().map(|g| Card { icon: "Monitor", kind: ("Placa de vídeo", "Graphics card"), name: g.name.clone(), detail: format!("driver {}", if g.driver.is_empty() { "--" } else { &g.driver }), links: setup::gpu_links(&g.name) }));
        l.extend(s.drives.iter().map(|d| Card { icon: "HardDrive", kind: ("Disco", "Disk"), name: d.model.clone(), detail: format!("{} · {}", d.bus, d.size.map_or("--".into(), |b| t.bytes(b as f64))), links: &[] }));
        let more = match &self.parts {
            Some(Ok(p)) => p.as_slice(),
            Some(Err(e)) => {
                ui::notice(ui, P.bad, &format!("{} {}", t.t("setuphub.failedHardware"), crate::explain(t, e)));
                &[]
            }
            None => {
                dh_core::ui::spinner(ui);
                &[]
            }
        };
        ui.columns(2, |cols| {
            for (i, c) in l.iter().chain(more).enumerate() {
                let ui = &mut cols[i % 2];
                ui::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui::icon(ui, c.icon, 14.0, P.muted);
                        ui.label(RichText::new(t.tx(c.kind.0, c.kind.1)).size(12.0).color(P.muted));
                    });
                    ui.add(egui::Label::new(RichText::new(if c.name.is_empty() { "--" } else { &c.name }).font(theme::medium(13.0)).color(P.strong)).wrap());
                    if !c.detail.is_empty() {
                        ui.label(RichText::new(&c.detail).size(12.0).color(P.muted));
                    }
                    ui.horizontal_wrapped(|ui| links(ui, c.links));
                });
                ui.add_space(6.0);
            }
        });
        ui::section(ui, t.t("setuphub.runtimesTitle"));
        ui::help(ui, t.t("setuphub.runtimesDesc"));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 18.0;
            links(ui, &setup::RUNTIMES);
        });
    }

    fn components(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let busy = self.restoring.running();
        if self.states.is_none() && !self.states_job.running() && !busy {
            self.states_job.start(ui.ctx(), restore::detect);
        }
        if let Some(r) = self.states_job.poll() {
            self.states = Some(r.unwrap_or_else(|()| Err(String::new())));
        }
        ui::help(ui, t.t("rstx.body"));
        if !ui::admin_gate(ui, t, "setuphub") {
            ui::help(ui, t.t("rstx.needAdmin"));
        }
        if !busy && !sys::elevated() && restore::wu_left() {
            ui::notice(ui, P.warn, t.tx("Uma restauração foi interrompida e deixou o Windows Update ligado. Abra o DarkHub como administrador: ele volta ao estado anterior sozinho.", "A restoration was interrupted and left Windows Update on. Open DarkHub as administrator: it goes back to its previous state by itself."));
        }
        let states = match &self.states {
            None if !busy => {
                ui.horizontal(|ui| {
                    dh_core::ui::spinner(ui);
                    ui.label(t.t("rstx.reading"));
                });
                return;
            }
            Some(Err(e)) => {
                ui::notice(ui, P.bad, &format!("{} {}", t.t("rstx.err.read"), crate::explain(t, e)));
                if ui::button(ui, t.t("rstx.refresh"), true).clicked() {
                    self.states = None;
                }
                return;
            }
            Some(Ok(s)) => s.clone(),
            None => HashMap::new(),
        };
        let lost = |s: Option<&State>| matches!(s, Some(State::Missing | State::Gone));
        let missing: Vec<&'static str> = restore::parts().iter().map(|p| p.id.as_str()).filter(|id| lost(states.get(id))).collect();
        ui.horizontal(|ui| {
            if ui::primary(ui, &format!("{} ({})", t.t("rstx.all"), missing.len()), !busy && !missing.is_empty() && sys::elevated()).clicked() {
                self.ask_restore = missing.clone();
            }
            if ui::button(ui, t.t("rstx.refresh"), !busy && !self.states_job.running()).clicked() {
                self.states = None;
            }
            let iso = self.iso.as_ref().map(|p| p.display().to_string());
            if ui::button(ui, iso.as_deref().unwrap_or(t.t("rstx.iso.btn")), !busy).on_hover_text(t.t("rstx.iso.none")).clicked() {
                let pick = rfd::FileDialog::new().set_title(t.t("rstx.iso.pick")).pick_folder();
                if let Some(d) = pick {
                    let ok = restore::iso_source(&d).is_some();
                    self.msg = (!ok).then(|| (false, t.tx("Esta pasta não é uma ISO do Windows montada (falta sources\\sxs).", "This folder is not a mounted Windows ISO (sources\\sxs is missing).").into()));
                    self.iso = ok.then_some(d);
                }
            }
        });
        if busy {
            self.restoring.progress(ui, t.t("rstx.working"));
            ui::help(ui, t.t("rstx.slow"));
        }
        if sys::elevated() && states.values().any(|s| *s == State::Unknown) {
            ui::notice(ui, P.warn, t.tx("O Windows não informou o estado de alguns componentes. O serviço Instalador de Módulos do Windows (TrustedInstaller) pode estar desativado; sem ele não dá para ler nem restaurar.", "Windows did not report the state of some components. The Windows Modules Installer service (TrustedInstaller) may be disabled; without it they cannot be read or restored."));
        }
        crate::message(ui, &self.msg);
        for g in ["media", "apps", "gaming", "system"] {
            ui.add_space(6.0);
            ui::section(ui, t.t(&format!("rstx.group.{g}")));
            for p in restore::parts().iter().filter(|p| p.group == g) {
                let id = p.id.as_str();
                let k = format!("rstx.item.{id}");
                let name = if t.t(&k) == k { p.label.as_str() } else { t.t(&k) };
                let st = states.get(id);
                let (label, color) = match st {
                    Some(State::Installed) => (t.t("rstx.state.installed"), P.ok),
                    Some(State::Missing | State::Gone) => (t.t("rstx.state.missing"), P.warn),
                    Some(State::Pending) => (t.t("rstx.reboot"), P.warn),
                    Some(State::Unavailable) => (t.t("rstx.state.unavailable"), P.muted),
                    _ => (t.t("rstx.state.unknown"), P.muted),
                };
                let detail = match self.done.get(id) {
                    Some(Err(e)) => match restore::reason(e) {
                        "source" => t.tx("O Windows Update não entregou os arquivos. Use uma ISO do Windows da mesma versão.", "Windows Update did not deliver the files. Use a Windows ISO of the same version.").into(),
                        "wsus" => t.tx("Uma política deste PC manda buscar atualizações num servidor da empresa, que não tem o arquivo.", "A policy on this PC sends updates to a company server that does not have the file.").into(),
                        "offered" => t.t("rstx.state.unavailable").into(),
                        "winget" => t.t("rstx.err.needsWinget").into(),
                        _ => format!("{}: {}", t.t("rstx.err.generic"), crate::explain(t, e)),
                    },
                    Some(Ok(true)) => t.t("rstx.reboot").into(),
                    Some(Ok(false)) => t.t("rstx.done").into(),
                    None if st == Some(&State::Gone) => t.t("rstx.payloadRemoved").into(),
                    None => String::new(),
                };
                crate::row(ui, name, &detail, |ui| {
                    if lost(st) && ui::button(ui, t.t("rstx.restore"), !busy && (sys::elevated() || p.kind == "store")).clicked() {
                        self.ask_restore = vec![id];
                    }
                    ui.label(RichText::new(label).size(12.0).color(color));
                });
                ui.add_space(3.0);
            }
        }
        if !self.ask_restore.is_empty() {
            let names: Vec<&str> = self.ask_restore.iter().filter_map(|id| restore::parts().iter().find(|p| p.id == *id)).map(|p| p.label.as_str()).collect();
            let text = format!("{}\n\n{}", names.join(", "), t.tx("Os arquivos vêm da Microsoft (Windows Update, Microsoft Store ou a sua ISO). Se o Windows Update estiver desligado, ele é ligado só durante a restauração.", "The files come from Microsoft (Windows Update, Microsoft Store or your ISO). If Windows Update is off, it is turned on only while restoring."));
            if let Some(yes) = ui::confirm(ui.ctx(), t, "rst-ask", t.t("rstx.title"), &text, t.t("rstx.restore")) {
                let mut ids = std::mem::take(&mut self.ask_restore);
                if yes {
                    self.msg = None;
                    // the store programs need winget: it goes first
                    ids.sort_by_key(|i| (*i != "winget", *i != "store"));
                    let sxs = self.iso.as_deref().and_then(restore::iso_source);
                    self.restoring.start(ui.ctx(), move |l| ids.iter().enumerate().filter_map(|(i, id)| {
                        let p = restore::parts().iter().find(|p| p.id == *id)?;
                        l.part(Some(i as f32 / ids.len() as f32));
                        l.line(p.label.clone());
                        Some((*id, restore::install(p, sxs.as_deref().filter(|_| p.iso_source), l)))
                    }).collect());
                }
            }
        }
    }
}

impl dh_core::Page for Page {
    fn start(&mut self, _ctx: &egui::Context) {
        if sys::elevated() && restore::wu_left() {
            std::thread::spawn(restore::wu_back); // what fails stays recorded for the next start
        }
    }

    fn open_tab(&mut self, t: &str) {
        self.tab = match t {
            "drivers" => Tab::Drivers,
            "restore" | "components" => Tab::Components,
            _ => Tab::Apps,
        };
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        if let Some(r) = self.install.poll() {
            self.installed(t, r);
        }
        if let Some(r) = self.restoring.poll() {
            let l = r.unwrap_or_default();
            if l.iter().any(|x| x.1.is_ok()) {
                activity::add(t.t("rstx.title"), &l.iter().filter(|x| x.1.is_ok()).map(|x| x.0).collect::<Vec<_>>().join(", "));
            }
            self.done.extend(l);
            self.states = None;
        }
        ui::title(ui, t.t("setuphub.title"), t.t("setuphub.subtitle"));
        ui::tabs(ui, &mut self.tab, &[(Tab::Apps, t.tx("Programas", "Programs")), (Tab::Drivers, t.t("setuphub.tab.drivers")), (Tab::Components, t.tx("Componentes do Windows", "Windows components"))]);
        match self.tab {
            Tab::Apps => self.apps(ui, cx),
            Tab::Drivers => self.drivers(ui, cx),
            Tab::Components => self.components(ui, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;
    #[test]
    fn failed_ones_stay_picked_and_the_message_says_which() {
        let t = I18n::new(Lang::Pt);
        let mut p = Page::default();
        p.picked.extend(["7zip.7zip", "Git.Git"]);
        // no activity is written: nothing here went well except the restart one, tested through the text
        p.installed(&t, Ok(vec![("Git.Git", Outcome::NotFound), ("7zip.7zip", Outcome::RebootFirst)]));
        let (ok, s) = p.msg.clone().unwrap();
        assert!(!ok && s.contains("0 de 2") && s.contains("Git") && s.contains("7-Zip"), "{s}");
        assert_eq!(p.picked.len(), 2);
    }
    #[test]
    fn every_category_has_a_name_in_both_languages() {
        for l in [Lang::Pt, Lang::En] {
            let t = I18n::new(l);
            for c in setup::CATALOG.iter() {
                assert!(!category(&t, c).contains("setuphub."), "{}", c.key);
            }
        }
    }
}
