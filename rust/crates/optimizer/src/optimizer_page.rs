use crate::apps::{self, Left, Program};
use crate::catalog::{Item, Risk};
use crate::engine::{Engine, State, Status, TEMPORARY, Val, engine};
use crate::search::{Goal, search};
use crate::work::{Act, Note, owner_name, run, why};
use crate::{defender, dns, maint, oldtcp, wintools};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, Page, sys};
use eframe::egui::{self, Align, Color32, Layout, RichText, Role, Ui, WidgetInfo};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

const ID: &str = "optimizer";

#[derive(Clone, Copy, PartialEq, Default)]
enum Tab {
    #[default]
    Tweaks,
    Gpu,
    Network,
    Priority,
    Programs,
    Apps,
    Windows,
    Defender,
    Startup,
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Show {
    #[default]
    All,
    On,
    Off,
}

/// Read on another thread the first time it is shown, and again after each change; the old value stays meanwhile.
struct Lazy<T> {
    job: Job<T>,
    value: Option<T>,
    stale: bool,
}

impl<T> Default for Lazy<T> {
    fn default() -> Self {
        Self { job: Job::default(), value: None, stale: true }
    }
}

impl<T: Send + 'static> Lazy<T> {
    fn get(&mut self, ctx: &egui::Context, read: impl FnOnce() -> T + Send + 'static) -> Option<&T> {
        if let Some(Ok(v)) = self.job.poll() {
            self.value = Some(v);
        }
        if self.stale && !self.job.running() {
            self.stale = false;
            self.job.start(ctx, read);
        }
        self.value.as_ref()
    }
}

struct Applied {
    owner: String,
    /// Setting, before, after.
    rows: Vec<(String, String, String)>,
}

struct Loaded {
    engine: &'static Engine,
    status: HashMap<String, Status>,
    applied: Vec<Applied>,
    /// TCP values of the first versions: still there, and removed before.
    old_tcp: (Vec<&'static str>, Vec<String>),
    /// What needs PowerShell is in too.
    full: bool,
}

struct Ask {
    question: String,
    text: String,
    go: String,
    acts: Vec<Act>,
}

type Line = (String, Result<Note, String>);

pub struct OptimizerPage {
    source: fn() -> &'static Engine,
    tab: Tab,
    load: Job<Loaded>,
    data: Option<Loaded>,
    stale: bool,
    work: Job<Vec<Line>>,
    /// Step running now, for the screen.
    step: Arc<Mutex<String>>,
    lines: Vec<Line>,
    explorer: bool,
    /// An uninstaller may stay open for as long as the user wants.
    leaving: bool,
    /// Something was just changed: old states are not shown as if they were new.
    changed: bool,
    ask: Option<Ask>,
    query: String,
    goal: Option<Goal>,
    show: Show,
    picked: BTreeSet<String>,
    programs: Lazy<Vec<Program>>,
    apps: Lazy<Result<HashSet<&'static str>, String>>,
    apps_picked: BTreeSet<&'static str>,
    features: Lazy<Result<HashMap<&'static str, wintools::Feature>, String>>,
    update: Job<Result<Vec<wintools::Finding>, String>>,
    findings: Option<Result<Vec<wintools::Finding>, String>>,
    defender: Lazy<Result<defender::Status, String>>,
    dns: Lazy<Option<dns::State>>,
    bench: Job<Vec<Option<f64>>>,
    speeds: Vec<Option<f64>>,
    custom_dns: (String, String),
    gpus: Lazy<Vec<(String, u32, bool)>>,
    exe: String,
    preference: u32,
    pick: Job<Option<String>>,
    proc: Option<(u32, String)>,
    class: usize,
}

impl Default for OptimizerPage {
    fn default() -> Self {
        Self {
            source: engine,
            tab: Tab::default(),
            load: Job::default(),
            data: None,
            stale: true,
            work: Job::default(),
            step: Arc::default(),
            lines: vec![],
            explorer: false,
            leaving: false,
            changed: false,
            ask: None,
            query: String::new(),
            goal: None,
            show: Show::default(),
            picked: BTreeSet::new(),
            programs: Lazy::default(),
            apps: Lazy::default(),
            apps_picked: BTreeSet::new(),
            features: Lazy::default(),
            update: Job::default(),
            findings: None,
            defender: Lazy::default(),
            dns: Lazy::default(),
            bench: Job::default(),
            speeds: vec![],
            custom_dns: Default::default(),
            gpus: Lazy::default(),
            exe: String::new(),
            preference: 2,
            pick: Job::default(),
            proc: None,
            class: 1,
        }
    }
}

fn fill(text: &str, data: &[(&str, &str)]) -> String {
    data.iter().fold(text.into(), |s, (k, v)| s.replace(&format!("{{{k}}}"), v))
}

fn show_val(v: Option<&Val>, t: &I18n) -> String {
    match v {
        None => t.tx("não existia", "did not exist").into(),
        Some(Val::Text(s)) => s.clone(),
        Some(Val::Reg { kind: 4, data }) if data.len() == 4 => u32::from_le_bytes([data[0], data[1], data[2], data[3]]).to_string(),
        Some(Val::Reg { kind: 1 | 2, data }) => String::from_utf16_lossy(&data.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect::<Vec<_>>()).trim_end_matches('\0').into(),
        Some(Val::Reg { data, .. }) => data.iter().take(16).map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" "),
    }
}

fn badge(ui: &mut Ui, text: &str, color: Color32) {
    egui::Frame::new().fill(color.gamma_multiply(0.12)).corner_radius(5).inner_margin(egui::Margin::symmetric(6, 1)).show(ui, |ui| ui.label(RichText::new(text).size(11.0).color(color)));
}

/// A button that says what it acts on to screen readers: the lists repeat the same words on every row.
fn act_button(ui: &mut Ui, verb: &str, on: &str, enabled: bool) -> bool {
    let r = ui::button(ui, verb, enabled);
    r.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, format!("{verb}: {on}")));
    r.clicked()
}

fn names(list: &[String], t: &I18n) -> String {
    const MAX: usize = 14;
    let mut s: String = list.iter().take(MAX).map(|n| format!("\n· {n}")).collect();
    if list.len() > MAX {
        s += &format!("\n{} {}", t.tx("e mais", "and"), if t.lang == dh_core::i18n::Lang::Pt { format!("{}", list.len() - MAX) } else { format!("{} more", list.len() - MAX) });
    }
    s
}

fn result(note: &Result<Note, String>, t: &I18n) -> (Color32, String) {
    match note {
        Ok(Note::Done) => (P.ok, t.tx("concluído e conferido", "done and checked").into()),
        Ok(Note::Relogin) => (P.ok, t.tx("feito; uma parte só aparece depois de sair e entrar no Windows", "done; part of it only shows after signing out and in").into()),
        Ok(Note::Restart) => (P.warn, t.tx("feito; reinicie o Windows para valer", "done; restart Windows for it to take effect").into()),
        Ok(Note::Freed(0)) => (P.ok, t.t("optimizer.audit.disk.nothing").into()),
        Ok(Note::Freed(b)) => (P.ok, fill(t.t("optimizer.audit.disk.freed"), &[("size", &t.bytes(*b as f64))])),
        Ok(Note::Ram(n, b)) => (P.ok, format!("{} {} ({n} {})", t.bytes(*b as f64), t.tx("a mais livres agora", "more free now"), t.tx("programas", "programs"))),
        Ok(Note::Text(s)) => (P.ok, s.clone()),
        Ok(Note::Partly(f)) => (P.warn, format!("{}: {}", t.tx("feito em parte; o Windows recusou", "partly done; Windows refused"), f.iter().map(|(s, e)| format!("{s} ({})", why(t, e))).collect::<Vec<_>>().join("; "))),
        Ok(Note::Left(l, _)) => (P.ok, format!("{} {}", t.tx("desinstalado; sobras encontradas:", "uninstalled; leftovers found:"), l.len())),
        Err(e) => (P.bad, why(t, e)),
    }
}

impl OptimizerPage {
    fn start(&mut self, ctx: &egui::Context, t: &I18n, acts: Vec<Act>) {
        let Some(d) = &self.data else { return };
        if self.work.running() || acts.is_empty() {
            return;
        }
        let e = d.engine;
        self.explorer = acts.iter().any(|a| matches!(a, Act::Item(id) | Act::Undo(id) | Act::Reset(id) if e.wants_explorer(id)));
        self.leaving = acts.iter().any(|a| matches!(a, Act::Uninstall(_)));
        let acts: Vec<(String, Act)> = acts.into_iter().map(|a| (a.name(e, t), a)).collect();
        let (step, c) = (self.step.clone(), ctx.clone());
        self.lines.clear();
        self.work.start(ctx, move || {
            let n = acts.len();
            acts.into_iter().enumerate().map(|(i, (name, act))| {
                *step.lock().unwrap_or_else(PoisonError::into_inner) = if n > 1 { format!("{}/{n} {name}", i + 1) } else { name.clone() };
                c.request_repaint();
                (name, run(e, act))
            }).collect()
        });
    }

    /// Runs at once what is light and can be undone; asks for the rest.
    fn request(&mut self, ctx: &egui::Context, t: &I18n, acts: Vec<Act>) {
        let Some(d) = &self.data else { return };
        let items: Vec<&Item> = acts.iter().filter_map(|a| if let Act::Item(id) = a { d.engine.cat.get(id) } else { None }).collect();
        let heavy = items.iter().any(|i| i.asks(t) || i.risk == Risk::Advanced);
        if !heavy && acts.len() <= 5 {
            return self.start(ctx, t, acts);
        }
        let mut text = match items.as_slice() {
            [one] if acts.len() == 1 => one.desc(t),
            _ => t.tx("Será feito, um por vez:", "This will be done, one at a time:").to_string() + &names(&acts.iter().map(|a| a.name(d.engine, t)).collect::<Vec<_>>(), t),
        };
        for i in &items {
            let w = i.warning(t);
            if !w.is_empty() {
                text += &if items.len() == 1 { format!("\n\n{w}") } else { format!("\n\n{}: {w}", i.title(t)) };
            }
        }
        if items.iter().any(|i| i.reboot) {
            text += &format!("\n\n{}", t.tx("Só vale depois de reiniciar o Windows.", "Takes effect after restarting Windows."));
        }
        self.ask = Some(Ask { question: t.t("optimizer.audit.confirm.title").into(), text, go: t.t("optimizer.audit.confirm.go").into(), acts });
    }

    fn poll(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        match self.load.poll() {
            Some(Ok(l)) => {
                let again = !l.full;
                self.data = Some(l);
                if again {
                    self.read(&ctx, t, true);
                }
            }
            Some(Err(())) => self.lines = vec![(t.t("optimizer.audit.statusCheckError").into(), Err(String::new()))],
            None => {}
        }
        if self.stale && !self.load.running() && !self.work.running() {
            self.stale = false;
            self.read(&ctx, t, false);
        }
        if let Some(r) = self.work.poll() {
            self.lines = r.unwrap_or_else(|()| vec![(t.tx("A tarefa parou de repente", "The task stopped unexpectedly").into(), Err(t.tx("confira o estado abaixo", "check the state below").into()))]);
            self.stale = true;
            self.changed = true;
            self.load = Job::default(); // a read that started before the change would show the old state
            ctx.request_repaint();
            self.picked.clear();
            self.apps_picked.clear();
            (self.programs.stale, self.apps.stale, self.features.stale, self.defender.stale, self.dns.stale, self.gpus.stale) = (true, true, true, true, true, true);
            let left = self.lines.iter().find_map(|l| if let Ok(Note::Left(l, _)) = &l.1 { Some(l.clone()) } else { None });
            if let Some(left) = left {
                let list: Vec<String> = left.iter().map(|l| match l {
                    Left::Folder(d, n) => format!("{} ({})", d.display(), t.bytes(*n as f64)),
                    Left::Key(k) => k.clone(),
                }).collect();
                self.ask = Some(Ask {
                    question: t.tx("Apagar o que o programa deixou?", "Delete what the program left behind?").into(),
                    text: format!("{}{}", t.tx("O programa foi desinstalado. Isto pode ter configurações e dados salvos dele, e não vai para a Lixeira:", "The program was uninstalled. This may hold its settings and saved data, and does not go to the Recycle Bin:"), names(&list, t)),
                    go: t.tx("Apagar", "Delete").into(),
                    acts: vec![Act::Leftovers(left)],
                });
            }
        }
        if let Some(a) = &self.ask
            && let Some(yes) = ui::confirm(&ctx, t, "optimizer-ask", &a.question, &a.text, &a.go)
        {
            let acts = self.ask.take().map(|a| a.acts).unwrap_or_default();
            if yes {
                self.start(&ctx, t, acts);
            }
        }
    }

    fn read(&mut self, ctx: &egui::Context, t: &I18n, full: bool) {
        let source = self.source;
        let t = I18n::new(t.lang);
        // the slow part stays as it was until it is read again
        let old = self.data.as_ref().filter(|_| !std::mem::take(&mut self.changed)).map(|d| d.status.clone()).unwrap_or_default();
        self.load.start(ctx, move || {
            let e = source();
            let mut status = e.status(!full);
            for (id, s) in &mut status {
                if s.state == State::Unknown(String::new()) && let Some(o) = old.get(id) {
                    s.state = o.state.clone();
                }
            }
            let applied = e.applied().into_iter().filter(|o| !o.starts_with(TEMPORARY)).map(|owner| {
                let rows = e.records(&owner).iter().map(|(on, prev, want)| (on.to_string(), show_val(prev.as_ref(), &t), show_val(Some(want), &t))).collect();
                Applied { owner, rows }
            }).collect();
            Loaded { engine: e, status, applied, old_tcp: (oldtcp::found(&*e.sys), oldtcp::removed()), full }
        });
    }

    fn results(&mut self, ui: &mut Ui, t: &I18n) {
        if self.work.running() {
            ui::card(ui, |ui| ui.horizontal(|ui| {
                dh_core::ui::spinner(ui);
                ui.label(self.step.lock().unwrap_or_else(PoisonError::into_inner).as_str());
                if self.leaving {
                    ui::help(ui, t.tx("Esperando você terminar no desinstalador.", "Waiting for you to finish in the uninstaller."));
                    if ui::button(ui, t.tx("Parar de esperar", "Stop waiting"), true).clicked() {
                        apps::GIVE_UP.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            }));
        } else if !self.lines.is_empty() {
            let mut close = false;
            let mut act = None;
            ui::card(ui, |ui| {
                ui.horizontal(|ui| {
                    let bad = self.lines.iter().filter(|l| l.1.is_err()).count();
                    ui::section(ui, &if bad == 0 { t.tx("Pronto", "Done").into() } else { format!("{bad} {}", t.tx("com falha", "failed")) });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close = ui::button(ui, t.tx("Fechar", "Close"), true).clicked();
                        if self.explorer && ui::button(ui, t.tx("Reiniciar o Explorador agora", "Restart Explorer now"), true).on_hover_text(t.tx("Fecha as janelas de pastas abertas. Sem isso, a mudança aparece quando você sair e entrar no Windows.", "Closes open folder windows. Without it, the change shows once you sign out and in.")).clicked() {
                            act = Some(Act::Explorer);
                        }
                    });
                });
                for (name, r) in &self.lines {
                    let (c, text) = result(r, t);
                    ui.horizontal_wrapped(|ui| {
                        ui::icon(ui, if r.is_ok() { "Check" } else { "X" }, 13.0, c);
                        ui.label(RichText::new(name).color(P.text));
                        ui.label(RichText::new(text).color(c));
                    });
                }
            });
            if let Some(a) = act {
                self.start(ui.ctx(), t, vec![a]);
            } else if close {
                self.lines.clear();
            }
        }
    }

    fn tweaks(&mut self, ui: &mut Ui, t: &I18n) {
        let busy = self.work.running();
        let up = sys::elevated();
        let Some(d) = &self.data else { return };
        let e = d.engine;
        let may = |id: &str| up || !e.cat.get(id).is_some_and(|i| i.admin);
        let on = |id: &str| d.status.get(id).is_some_and(|s| s.state == State::On);
        let here = |id: &str| d.status.get(id).is_none_or(|s| s.state != State::Absent);
        let mut want: Vec<Act> = vec![];
        let mut ask = None;
        let set_of = |ids: &[&str]| -> Vec<Act> { ids.iter().filter(|id| !on(id) && here(id) && may(id)).map(|id| Act::Item((*id).into())).collect() };

        let mut quick = e.cat.recommended();
        let n = quick.len();
        quick.extend(["optimizer:cleanTemp", "optimizer:flushDns"]);
        let todo = quick[..n].iter().filter(|id| !on(id) && here(id)).count();
        ui::card(ui, |ui| {
            ui::section(ui, t.t("optui.quick.title"));
            ui::help(ui, &fill(t.t("optui.quick.desc"), &[("n", &n.to_string())]));
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if ui::primary(ui, t.t("optui.quick.apply"), !busy).clicked() {
                    ask = Some(set_of(&quick));
                }
                if ui::button(ui, t.t("optimizer.audit.restorePointBtn"), !busy && up).clicked() {
                    want.push(Act::RestorePoint);
                }
                let c = if todo == 0 { P.ok } else { P.muted };
                ui.label(RichText::new(if todo == 0 { t.tx("Os ajustes essenciais já estão ativos.", "The essential tweaks are already on.").into() } else { format!("{} {}", todo, t.tx("ainda não aplicados", "not applied yet")) }).color(c));
                let locked = quick.iter().filter(|id| !on(id) && here(id) && !may(id)).count();
                if locked > 0 {
                    ui.label(RichText::new(format!("({locked} {})", t.tx("só com administrador", "administrator only"))).color(P.warn));
                }
            });
            dh_core::ui::fold(t.t("optui.quick.profiles")).show(ui, |ui| {
                for p in &e.cat.profiles {
                    let ids: Vec<&str> = p.items.iter().map(String::as_str).collect();
                    let acts = set_of(&ids);
                    ui.horizontal(|ui| {
                        let keys = [format!("optimizer.audit.profile.{}.name", p.id), format!("optimizer.audit.profile.{}.desc", p.id)];
                        let (name, desc) = if p.id == "lowLatency" {
                            (t.tx("Latência mínima", "Lowest latency"), t.tx("Kernel e timer, rede e processador ajustados para resposta rápida. Aumenta o consumo de energia.", "Kernel and timer, network and processor tuned for quick response. Uses more power."))
                        } else if p.id == "advanced" {
                            (t.t(&keys[0]), t.tx("Perfil Jogos + telemetria, localização, IA, hibernação, BitLocker automático, desinstalar OneDrive, desativar serviços e desligar VBS/Integridade de Memória. REDUZ a segurança; cada item tem seu próprio aviso.", "Gaming Profile + telemetry, location, AI, hibernation, automatic BitLocker, uninstall OneDrive, disable services and turn off VBS/Memory Integrity. REDUCES security; each item has its own warning."))
                        } else {
                            (t.t(&keys[0]), t.t(&keys[1]))
                        };
                        if act_button(ui, &fill(t.t("optimizer.audit.profile.applyBtn"), &[("n", &acts.len().to_string())]), name, !busy && !acts.is_empty()) {
                            ask = Some(acts);
                        }
                        ui.vertical(|ui| {
                            ui.label(RichText::new(name).color(P.strong));
                            ui::help(ui, desc);
                        });
                    });
                }
            });
        });

        ui::card(ui, |ui| {
            ui::section(ui, t.tx("Ações rápidas", "Quick actions"));
            ui.horizontal_wrapped(|ui| {
                for (id, text) in [("optimizer:optimizeRAM", t.t("optimizer.hero.ramTitle")), ("optimizer:cleanTemp", t.t("optimizer.hero.diskTitle")), ("optimizer:flushDns", t.t("optimizer.hero.dnsTitle")), ("optimizer:optimizeAudioLatency", t.t("optimizer.audit.hero.audioTitle"))] {
                    let tip = e.cat.get(id).map(|i| i.desc(t)).unwrap_or_default();
                    if ui::button(ui, text, !busy && may(id)).on_hover_text(tip).clicked() {
                        want.push(Act::Item(id.into()));
                    }
                }
            });
        });

        if !d.applied.is_empty() {
            ui::card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui::section(ui, &format!("{} ({})", t.tx("O que o DarkHub mudou", "What DarkHub changed"), d.applied.len()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui::button(ui, t.tx("Desfazer tudo", "Undo everything"), !busy).clicked() {
                            self.ask = Some(Ask {
                                question: t.tx("Desfazer tudo o que o DarkHub mudou?", "Undo everything DarkHub changed?").into(),
                                text: t.tx("Cada configuração volta ao valor exato que tinha antes. O que você nunca mudou pelo DarkHub não é tocado.", "Every setting returns to the exact value it had before. What you never changed through DarkHub is not touched.").to_string()
                                    + if d.applied.iter().any(|a| a.owner == "optimizer:removeCapabilities") { t.tx(" Exceção: os recursos opcionais removidos precisam ser baixados de novo pelo Windows Update; isso pode demorar muito ou falhar.", " Exception: the removed optional features have to be downloaded again from Windows Update; that can take very long or fail.") } else { "" }
                                    + &names(&d.applied.iter().map(|a| owner_name(e, &a.owner, t)).collect::<Vec<_>>(), t),
                                go: t.t("optimizer.audit.revertAll.go").into(),
                                acts: d.applied.iter().map(|a| Act::Undo(a.owner.clone())).collect(),
                            });
                        }
                    });
                });
                dh_core::ui::fold(t.tx("Ver a lista e os valores anteriores", "See the list and the previous values")).show(ui, |ui| {
                    for a in &d.applied {
                        let name = owner_name(e, &a.owner, t);
                        ui.horizontal(|ui| {
                            if act_button(ui, t.tx("Desfazer", "Undo"), &name, !busy) {
                                want.push(Act::Undo(a.owner.clone()));
                            }
                            dh_core::ui::fold(&name).id_salt(&a.owner).show(ui, |ui| rows(ui, &a.rows, t));
                        });
                    }
                });
            });
        }

        ui.add_space(6.0);
        ui::section(ui, t.t("optui.advanced.title"));
        ui.horizontal_wrapped(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.query).hint_text(t.t("optui.searchPlaceholder")).desired_width(420.0));
            r.widget_info(|| WidgetInfo::text_edit(true, "", &self.query, t.tx("Buscar ajuste", "Search tweak")));
            for (s, k) in [(Show::All, "optui.status.all"), (Show::On, "optui.status.on"), (Show::Off, "optui.status.off")] {
                dh_core::ui::choice(ui, &mut self.show, s, t.t(k));
            }
            if !self.query.is_empty() || self.goal.is_some() || self.show != Show::All {
                if ui::button(ui, t.t("optui.clearFilters"), true).clicked() {
                    self.query.clear();
                    self.goal = None;
                    self.show = Show::All;
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            dh_core::ui::choice(ui, &mut self.goal, None, t.t("optui.goal.all"));
            for g in Goal::ALL {
                dh_core::ui::choice(ui, &mut self.goal, Some(g), t.t(g.key()));
            }
        });
        let found: Vec<&Item> = search(e.cat.listed(), &self.query, t).into_iter().filter(|i| self.goal.is_none_or(|g| g == Goal::of(&i.category)) && match self.show {
            Show::All => true,
            Show::On => d.status.get(&i.id).is_some_and(|s| matches!(s.state, State::On | State::Partial(..))),
            Show::Off => d.status.get(&i.id).is_some_and(|s| matches!(s.state, State::Off | State::Partial(..))),
        }).collect();
        if !self.picked.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(fill(t.t("optimizer.audit.selectedCount"), &[("n", &self.picked.len().to_string())])).color(P.strong));
                let ids: Vec<&str> = self.picked.iter().map(String::as_str).collect();
                let acts = set_of(&ids);
                if ui::button(ui, &fill(t.t("optimizer.audit.applySelected"), &[("n", &acts.len().to_string())]), !busy && !acts.is_empty()).clicked() {
                    want.extend(acts);
                }
                let back: Vec<Act> = ids.iter().filter(|i| d.status.get(**i).is_some_and(|s| s.ours)).map(|i| Act::Undo((*i).into())).collect();
                if ui::button(ui, &format!("{} ({})", t.t("optui.revertSelected"), back.len()), !busy && !back.is_empty()).clicked() {
                    want.extend(back);
                }
                if ui::button(ui, t.t("optimizer.audit.deselect"), true).clicked() {
                    self.picked.clear();
                }
            });
        }
        ui.add_space(4.0);
        if found.is_empty() {
            ui::help(ui, t.tx("Nenhum ajuste encontrado. Tente outra palavra ou limpe os filtros.", "No tweak found. Try another word or clear the filters."));
        }
        // nothing typed or chosen: one folded group per goal, so the page stays short
        if self.query.trim().is_empty() && self.goal.is_none() && self.show == Show::All {
            for g in Goal::ALL {
                let of: Vec<&Item> = found.iter().filter(|i| Goal::of(&i.category) == g).copied().collect();
                let active = of.iter().filter(|i| on(&i.id)).count();
                let count = fill(t.t("optui.groupCount"), &[("applied", &active.to_string()), ("total", &of.iter().filter(|i| !i.action).count().to_string())]);
                dh_core::ui::fold(RichText::new(format!("{}   {count}", t.t(g.key()))).font(theme::semibold(13.5))).id_salt(g.key()).show(ui, |ui| {
                    ui::help(ui, t.t(&g.key().replace("goal", "goalDesc")));
                    for i in of {
                        row(ui, t, i, d, &mut self.picked, busy, up, &mut want);
                    }
                });
            }
        } else {
            for i in found {
                row(ui, t, i, d, &mut self.picked, busy, up, &mut want);
            }
        }
        if let Some(acts) = ask {
            // a whole set always shows first what it will do
            let list: Vec<String> = acts.iter().map(|a| a.name(e, t)).collect();
            if acts.len() <= 5 && !acts.is_empty() {
                self.ask = Some(Ask { question: t.t("optimizer.audit.confirm.title").into(), text: t.tx("Será feito, um por vez:", "This will be done, one at a time:").to_string() + &names(&list, t), go: t.t("optimizer.audit.confirm.go").into(), acts });
            } else {
                self.request(ui.ctx(), t, acts);
            }
        } else if !want.is_empty() {
            self.request(ui.ctx(), t, want);
        }
    }

    fn gpu(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let ctx = ui.ctx().clone();
        let (busy, up) = (self.work.running(), sys::elevated());
        let mut act = None;
        if let Some(d) = &self.data {
            let (on, off) = (d.status.get("group:hags"), d.status.get("group:hags-off"));
            let state = |s: Option<&Status>| s.is_some_and(|s| s.state == State::On);
            let ours = [("group:hags", on), ("group:hags-off", off)].into_iter().find(|s| s.1.is_some_and(|s| s.ours)).map(|s| s.0);
            ui::card(ui, |ui| {
                ui::section(ui, t.t("optimizer.gpu.hagsTitle"));
                ui::help(ui, t.t("optimizer.audit.hags.desc"));
                ui.label(format!("{} {}", t.t("optimizer.audit.hags.statusLabel"), if state(on) { t.t("optimizer.hags.enabled") } else if state(off) { t.t("optimizer.hags.disabled") } else { t.t("optimizer.audit.hags.defaultState") }));
                ui.horizontal_wrapped(|ui| {
                    if ui::button(ui, t.t("optimizer.hags.enableBtn"), !busy && up && !state(on)).clicked() {
                        act = Some(Act::Item("group:hags".into()));
                    }
                    if ui::button(ui, t.t("optimizer.hags.disableBtn"), !busy && up && !state(off)).clicked() {
                        act = Some(Act::Item("group:hags-off".into()));
                    }
                    if let Some(id) = ours && ui::button(ui, t.t("optimizer.audit.hags.revertBtn"), !busy && up).clicked() {
                        act = Some(Act::Undo(id.into()));
                    }
                    ui::help(ui, t.t("optimizer.hags.restartNote"));
                });
            });
        }
        if let Some(Ok(Some(p))) = self.pick.poll() {
            self.exe = p;
        }
        let list = self.gpus.get(&ctx, || apps::gpu_list().into_iter().map(|(p, n)| { let there = std::path::Path::new(&p).is_file(); (p, n, there) }).collect());
        ui::card(ui, |ui| {
            ui::section(ui, t.t("optimizer.audit.gpu.title"));
            ui::help(ui, t.t("optimizer.audit.gpu.desc"));
            let s = cx.sensors.snapshot();
            if let [g] = s.gpus.as_slice() {
                ui::notice(ui, P.warn, &fill(t.t("optimizer.audit.gpu.single"), &[("name", &g.name)]));
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                let l = ui.label(t.t("optimizer.audit.gpu.pathLabel"));
                ui.add(egui::TextEdit::singleline(&mut self.exe).desired_width(420.0)).labelled_by(l.id);
                if ui::button(ui, t.t("optimizer.audit.gpu.browse"), !self.pick.running()).clicked() {
                    self.pick.start(&ctx, || rfd::FileDialog::new().add_filter("exe", &["exe"]).pick_file().map(|p| p.display().to_string()));
                }
            });
            ui.horizontal_wrapped(|ui| {
                for (n, k) in [(2, "optimizer.audit.gpu.high"), (1, "optimizer.audit.gpu.saving"), (0, "optimizer.audit.gpu.default")] {
                    dh_core::ui::radio(ui, &mut self.preference, n, t.t(k));
                }
            });
            if ui::primary(ui, t.t("optimizer.audit.gpu.applyBtn"), !busy && !self.exe.trim().is_empty()).clicked() {
                act = Some(Act::Gpu(self.exe.trim().trim_matches('"').into(), self.preference));
            }
        });
        ui::card(ui, |ui| {
            ui::section(ui, t.t("optimizer.audit.gpu.listTitle"));
            match list {
                None => drop(dh_core::ui::spinner(ui)),
                Some(l) if l.is_empty() => drop(ui::help(ui, t.t("optimizer.audit.gpu.empty"))),
                Some(l) => for (exe, p, there) in l {
                    ui.horizontal_wrapped(|ui| {
                        if act_button(ui, t.t("optimizer.gpu.removeButton"), exe, !busy) {
                            act = Some(Act::GpuClear(exe.clone()));
                        }
                        ui.label(exe);
                        badge(ui, t.t(["optimizer.audit.gpu.badgeDefault", "optimizer.audit.gpu.badgeSaving", "optimizer.audit.gpu.badgeHigh"][(*p).min(2) as usize]), P.soft);
                        if !there {
                            badge(ui, t.t("optimizer.audit.gpu.missing"), P.warn);
                        }
                    });
                },
            }
        });
        if let Some(a) = act {
            self.start(&ctx, t, vec![a]);
        }
    }

    fn network(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        let (busy, up) = (self.work.running(), sys::elevated());
        let mut want = vec![];
        if let Some(d) = &self.data {
            ui::card(ui, |ui| {
                ui::section(ui, t.t("optimizer.audit.net.title"));
                for id in ["optimizer:advancedNetwork", "optimizer:networkExtreme"] {
                    if let Some(i) = d.engine.cat.get(id) {
                        row(ui, t, i, d, &mut self.picked, busy, up, &mut want);
                    }
                }
            });
            let (there, gone) = &d.old_tcp;
            if !there.is_empty() || !gone.is_empty() {
                ui::card(ui, |ui| {
                    ui::section(ui, t.tx("Sobras de versões antigas do DarkHub", "Leftovers of old DarkHub versions"));
                    if !there.is_empty() {
                        ui::help(ui, &format!("{} {}", t.tx("As primeiras versões gravavam estes valores na chave geral do TCP/IP, onde não ajudam. Só saem os que têm exatamente o número que o DarkHub gravava:", "The first versions wrote these values in the global TCP/IP key, where they do not help. Only those with exactly the number DarkHub wrote are removed:"), there.join(", ")));
                        if ui::button(ui, t.tx("Remover valores antigos", "Remove old values"), !busy && up).clicked() {
                            want.push(Act::OldTcp(true));
                        }
                    }
                    if !gone.is_empty() {
                        ui::help(ui, &format!("{} {}", t.tx("Já removidos:", "Already removed:"), gone.join(", ")));
                        if ui::button(ui, t.tx("Devolver", "Put back"), !busy && up).clicked() {
                            want.push(Act::OldTcp(false));
                        }
                    }
                });
            }
        }
        if let Some(Ok(s)) = self.bench.poll() {
            self.speeds = s;
        }
        let state = self.dns.get(&ctx, dns::state);
        let changed = self.data.as_ref().is_some_and(|d| d.applied.iter().any(|a| a.owner == dns::OWNER));
        let mut ask = None;
        ui::card(ui, |ui| {
            ui::section(ui, t.t("optimizer.audit.dns.title"));
            let (name, now) = match state {
                None => (t.t("optimizer.audit.dns.detecting").into(), String::new()),
                Some(None) => ("--".into(), String::new()),
                Some(Some(s)) => (s.adapter.clone(), if s.fixed { s.servers.join(", ") } else { format!("{} ({})", s.servers.join(", "), t.t("optimizer.audit.dns.dhcp")) }),
            };
            ui::facts(ui, "dns-now", &[(t.t("optimizer.audit.dns.adapter").into(), name), (t.t("optimizer.audit.dns.current").into(), now), ("DNS IPv6:".into(), state.and_then(Option::as_ref).filter(|s| !s.six.is_empty()).map_or("--".into(), |s| s.six.join(", ")))]);
            if state.and_then(Option::as_ref).is_some_and(|s| s.fixed && !s.six.is_empty() && !s.six_fixed) {
                ui::notice(ui, P.warn, t.tx("Esta conexão também usa IPv6, e os servidores dele ainda são os da sua rede: parte dos sites continua passando por eles. Cloudflare, Google, Quad9, OpenDNS e AdGuard trocam os dois.", "This connection also uses IPv6, and its servers are still the ones of your network: some sites keep going through them. Cloudflare, Google, Quad9, OpenDNS and AdGuard change both."));
            }
            ui.horizontal_wrapped(|ui| {
                if ui::primary(ui, t.t("optimizer.audit.dns.benchBtn"), !self.bench.running()).clicked() {
                    self.bench.start(&ctx, dns::benchmark);
                }
                if changed && ui::button(ui, t.t("optimizer.audit.dns.restoreBtn"), !busy && up).clicked() {
                    want.push(Act::Undo(dns::OWNER.into()));
                }
                if self.bench.running() {
                    dh_core::ui::spinner(ui);
                }
            });
            let Some(d) = &self.data else { return };
            let list = &d.engine.cat.dns;
            let failed = self.speeds.iter().filter(|s| s.is_none()).count();
            ui::help(ui, &if self.speeds.is_empty() { t.t("optimizer.audit.dns.preMeasure").to_string() } else if failed == list.len() { t.t("optimizer.audit.dns.noneAnswered").into() } else { fill(t.t("optimizer.audit.dns.measured"), &[("f", &failed.to_string())]) });
            let mut order: Vec<usize> = (0..list.len()).filter(|i| self.speeds.get(*i).is_none_or(Option::is_some)).collect();
            order.sort_by(|a, b| {
                let v = |i: &usize| self.speeds.get(*i).copied().flatten().unwrap_or(0.0);
                v(a).total_cmp(&v(b))
            });
            egui::Grid::new("dns-list").num_columns(4).spacing([20.0, 6.0]).striped(true).show(ui, |ui| {
                for i in order {
                    let (name, p, s, trusted) = &list[i];
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(name).color(P.strong));
                        if !trusted {
                            badge(ui, t.t("optimizer.audit.dns.unverified"), P.warn);
                        }
                    });
                    ui.label(RichText::new(format!("{p}, {s}")).font(theme::mono(12.0)));
                    ui.label(self.speeds.get(i).copied().flatten().map_or(t.t("optimizer.audit.dns.notMeasured").into(), |ms| format!("{} ms", t.num(ms, 0))));
                    if act_button(ui, t.tx("Usar", "Use"), name, !busy && up) {
                        let a = Act::Dns(p.clone(), s.clone());
                        if *trusted { want.push(a) } else { ask = Some(a) }
                    }
                    ui.end_row();
                }
            });
            dh_core::ui::fold(t.tx("Usar outros servidores", "Use other servers")).show(ui, |ui| ui.horizontal(|ui| {
                for (v, hint) in [(&mut self.custom_dns.0, t.tx("Principal", "Primary")), (&mut self.custom_dns.1, t.tx("Secundário", "Secondary"))] {
                    let l = ui.label(hint);
                    ui.add(egui::TextEdit::singleline(v).desired_width(130.0)).labelled_by(l.id);
                }
                let ok = dns::usable(&self.custom_dns.0) && dns::usable(&self.custom_dns.1);
                if ui::button(ui, t.t("optimizer.audit.apply"), !busy && up && ok).clicked() {
                    ask = Some(Act::Dns(self.custom_dns.0.trim().into(), self.custom_dns.1.trim().into()));
                }
            }));
        });
        if let Some(a) = ask {
            self.ask = Some(Ask { question: t.t("optimizer.audit.dns.unverifiedTitle").into(), text: t.t("optimizer.audit.dns.unverifiedBody").into(), go: t.t("optimizer.audit.apply").into(), acts: vec![a] });
        } else if !want.is_empty() {
            self.request(&ctx, t, want);
        }
    }

    fn priority(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let s = cx.sensors.snapshot();
        let mut act = None;
        ui::card(ui, |ui| {
            ui::section(ui, t.t("optimizer.audit.proc.title"));
            ui::help(ui, t.t("optimizer.audit.proc.desc"));
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                let l = ui.label(t.t("optimizer.audit.proc.selected"));
                ui.label(RichText::new(self.proc.as_ref().map_or("--".into(), |p| format!("{} ({})", p.1, p.0))).color(P.strong));
                dh_core::ui::combo("class").width(230.0).selected_text(t.t(apps::PRIORITIES[self.class].0)).show_ui(ui, |ui| {
                    for (i, p) in apps::PRIORITIES.iter().enumerate() {
                        dh_core::ui::choice(ui, &mut self.class, i, t.t(p.0));
                    }
                }).response.labelled_by(l.id);
                if ui::primary(ui, t.t("optimizer.audit.proc.applyBtn"), !self.work.running() && self.proc.is_some()).clicked() && let Some((pid, name)) = self.proc.clone() {
                    act = Some(Act::Priority(pid, name, apps::PRIORITIES[self.class].1));
                }
            });
        });
        let r = ui.add(egui::TextEdit::singleline(&mut self.query).hint_text(t.t("optimizer.audit.proc.search")).desired_width(360.0));
        r.widget_info(|| WidgetInfo::text_edit(true, "", &self.query, t.tx("Buscar processo", "Search process")));
        let q = self.query.trim().to_lowercase();
        let mut list: Vec<_> = s.procs.iter().filter(|p| p.pid > 4 && (q.is_empty() || p.name.to_lowercase().contains(&q) || p.pid.to_string() == q)).collect();
        list.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.mem.cmp(&a.mem)));
        if s.procs.is_empty() {
            dh_core::ui::spinner(ui);
        } else {
            ui::card(ui, |ui| egui::ScrollArea::vertical().max_height(460.0).auto_shrink([false, true]).show_rows(ui, 30.0, list.len(), |ui, range| {
                for p in &list[range] {
                    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 30.0), Layout::left_to_right(Align::Center), |ui| {
                        let locked = maint::critical(&p.name) || p.name.eq_ignore_ascii_case("explorer.exe");
                        let on = self.proc.as_ref().is_some_and(|x| x.0 == p.pid);
                        if ui.add_enabled(!locked, egui::Button::selectable(on, format!("{} ({})", p.name, p.pid))).clicked() {
                            self.proc = Some((p.pid, p.name.clone()));
                        }
                        if locked {
                            badge(ui, t.t("optimizer.audit.proc.criticalBadge"), P.muted);
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(format!("{}%   {}", t.num(p.cpu.into(), 1), t.bytes(p.mem as f64))).font(theme::mono(12.0)).color(P.muted)));
                    });
                }
            }));
        }
        if let Some(a) = act {
            if self.class == 0 {
                self.ask = Some(Ask { question: t.t("optimizer.audit.proc.rtTitle").into(), text: t.t("optimizer.audit.proc.rtBody").into(), go: t.t("optimizer.audit.apply").into(), acts: vec![a] });
            } else {
                self.start(ui.ctx(), t, vec![a]);
            }
        }
    }

    fn programs(&mut self, ui: &mut Ui, t: &I18n) {
        let busy = self.work.running();
        ui::help(ui, t.tx("Abre o desinstalador do próprio programa e confere no Windows se ele saiu. Se sobrarem pastas ou chaves dele, a lista aparece antes de apagar.", "Opens the program's own uninstaller and checks with Windows that it is gone. If folders or keys of it are left, the list is shown before anything is deleted."));
        let r = ui.add(egui::TextEdit::singleline(&mut self.query).hint_text(t.t("optimizer.uninstaller.search")).desired_width(420.0));
        r.widget_info(|| WidgetInfo::text_edit(true, "", &self.query, t.tx("Buscar programa", "Search program")));
        let q = self.query.trim().to_lowercase();
        let Some(list) = self.programs.get(ui.ctx(), apps::programs) else {
            ui.horizontal(|ui| (dh_core::ui::spinner(ui), ui.label(t.t("optimizer.audit.prog.loading"))));
            return;
        };
        let list: Vec<&Program> = list.iter().filter(|p| q.is_empty() || p.name.to_lowercase().contains(&q) || p.publisher.to_lowercase().contains(&q)).collect();
        ui::help(ui, &format!("{} {}", list.len(), t.tx("programas", "programs")));
        let mut ask = None;
        ui::card(ui, |ui| {
            if list.is_empty() {
                ui::help(ui, t.t("optimizer.uninstaller.empty"));
            }
            for p in list {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width() - 130.0);
                        ui.add(egui::Label::new(RichText::new(&p.name).color(P.strong)).truncate());
                        ui::help(ui, &[p.version.as_str(), p.publisher.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if act_button(ui, t.t("optimizer.audit.prog.confirmBtn"), &p.name, !busy) {
                            ask = Some(p.clone());
                        }
                    });
                });
            }
        });
        if let Some(p) = ask {
            self.ask = Some(Ask {
                question: fill(t.t("optimizer.audit.prog.confirmTitle"), &[("name", &p.name)]),
                text: t.tx("O desinstalador do programa vai abrir; siga as telas dele. O DarkHub não apaga nada por conta própria.", "The program's uninstaller will open; follow its screens. DarkHub deletes nothing by itself.").into(),
                go: t.t("optimizer.audit.prog.confirmBtn").into(),
                acts: vec![Act::Uninstall(p)],
            });
        }
    }

    fn debloat(&mut self, ui: &mut Ui, t: &I18n) {
        let (busy, up) = (self.work.running(), sys::elevated());
        let Some(d) = &self.data else { return };
        ui::help(ui, t.tx("Remove aplicativos que vêm com o Windows, para todos os usuários. Só mostra os da lista do DarkHub que estão instalados.", "Removes apps that come with Windows, for every user. Only shows the ones on DarkHub's list that are installed."));
        let have = match self.apps.get(ui.ctx(), apps::installed_apps) {
            None => {
                ui.horizontal(|ui| (dh_core::ui::spinner(ui), ui.label(t.t("optimizer.audit.debloat.loading"))));
                return;
            }
            Some(Err(e)) => {
                ui::notice(ui, P.bad, &format!("{}: {}", t.t("optimizer.audit.debloat.loadFail"), why(t, e)));
                return;
            }
            Some(Ok(h)) => h,
        };
        ui::card(ui, |ui| {
            let list: Vec<_> = d.engine.cat.bloatware.iter().filter(|b| have.contains(b.0.as_str())).collect();
            if list.is_empty() {
                ui::help(ui, t.tx("Nenhum dos aplicativos da lista está instalado.", "None of the listed apps is installed."));
            }
            for (id, name) in list {
                let mut on = self.apps_picked.contains(id.as_str());
                if dh_core::ui::check(ui, &mut on, name).on_hover_text(id).changed() {
                    if on { self.apps_picked.insert(id) } else { self.apps_picked.remove(id.as_str()) };
                }
            }
        });
        if ui::danger(ui, &fill(t.t("optimizer.audit.debloat.removeBtn"), &[("n", &self.apps_picked.len().to_string())]), !busy && up && !self.apps_picked.is_empty()).clicked() {
            let ids: Vec<&'static str> = self.apps_picked.iter().copied().collect();
            let list: Vec<String> = d.engine.cat.bloatware.iter().filter(|b| ids.contains(&b.0.as_str())).map(|b| b.1.clone()).collect();
            self.ask = Some(Ask {
                question: t.t("optimizer.audit.debloat.confirmTitle").into(),
                text: t.tx("Serão removidos para todos os usuários deste PC. Voltam pela Microsoft Store, mas os dados salvos dentro deles podem se perder:", "They will be removed for every user of this PC. They can return through the Microsoft Store, but data saved inside them may be lost:").to_string() + &names(&list, t),
                go: t.t("optimizer.audit.debloat.confirmBtn").into(),
                acts: vec![Act::RemoveApps(ids)],
            });
        }
    }

    fn windows(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        let (busy, up) = (self.work.running(), sys::elevated());
        let Some(d) = &self.data else { return };
        let cat = d.engine.cat;
        let mut ask: Option<(String, Act)> = None;
        if let Some(r) = self.update.poll() {
            self.findings = Some(r.unwrap_or_else(|()| Err(t.t("wintools.fail").into())));
        }
        ui::card(ui, |ui| {
            ui::section(ui, t.tx("Windows Update não baixa?", "Windows Update not downloading?"));
            ui::help(ui, t.tx("Confere serviços, políticas, hosts, DNS, portas, proxy, relógio e espaço em disco. Só lê, não muda nada.", "Checks services, policies, hosts, DNS, ports, proxy, clock and disk space. It only reads and changes nothing."));
            ui.horizontal(|ui| {
                if ui::button(ui, t.tx("Diagnosticar", "Diagnose"), !self.update.running()).clicked() {
                    self.update.start(&ctx, wintools::diagnose_update);
                }
                if self.update.running() {
                    dh_core::ui::spinner(ui);
                }
            });
            match &self.findings {
                None => {}
                Some(Err(e)) => ui::notice(ui, P.bad, e),
                Some(Ok(f)) if f.is_empty() => ui::notice(ui, P.ok, t.tx("Nada encontrado que impeça o Windows Update.", "Nothing found that blocks Windows Update.")),
                Some(Ok(f)) => for x in f {
                    let data: Vec<(&str, &str)> = x.data.iter().map(|d| (d.0, d.1.as_str())).collect();
                    ui::notice(ui, if x.bad { P.bad } else { P.warn }, &format!("{}\n{}", fill(t.t(&format!("wudiag.{}", x.id)), &data), fill(t.t(&format!("wudiag.{}.fix", x.id)), &data)));
                },
            }
        });
        let mut tools = |ui: &mut Ui, ids: &[&'static str]| for id in ids {
            let name = t.t(&format!("wintools.action.{id}")).to_string();
            let desc = t.t(&format!("wintools.action.{id}.desc")).to_string();
            ui.horizontal(|ui| {
                if act_button(ui, t.t("wintools.run"), &name, !busy && (up || !Act::Tool(id).admin(d.engine))) {
                    ask = Some((format!("{name}\n\n{desc}"), Act::Tool(id)));
                }
                ui.vertical(|ui| {
                    ui.label(RichText::new(&name).color(P.strong));
                    ui::help(ui, &desc);
                });
            });
            ui.add_space(4.0);
        };
        ui::card(ui, |ui| {
            ui::section(ui, t.t("wintools.repairs.title"));
            tools(ui, &wintools::REPAIRS);
            dh_core::ui::fold(t.t("wintools.advanced.title")).show(ui, |ui| tools(ui, &wintools::ADVANCED));
        });
        let states = self.features.get(&ctx, wintools::features);
        ui::card(ui, |ui| {
            ui::section(ui, t.t("wintools.features.title"));
            ui::help(ui, t.t("wintools.features.help"));
            if let Some(Err(e)) = states {
                ui::notice(ui, P.bad, &format!("{} {}", t.t("wintools.readFail"), why(t, e)));
            }
            for (id, _, _) in &cat.features {
                let name = t.t(&format!("wintools.feature.{id}")).to_string();
                let desc = t.t(&format!("wintools.feature.{id}.desc")).to_string();
                let s = states.and_then(|s| s.as_ref().ok()).and_then(|s| s.get(id.as_str()));
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width() - 230.0);
                        ui.label(RichText::new(&name).color(P.strong));
                        ui::help(ui, &desc);
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        use wintools::Feature::*;
                        let (label, c) = match s { None => ("wintools.state.loading", P.muted), Some(On) => ("wintools.state.enabled", P.ok), Some(Off) => ("wintools.state.disabled", P.muted), Some(Missing) => ("wintools.state.unavailable", P.muted) };
                        if let Some(on @ (On | Off)) = s {
                            let to = *on == Off;
                            if act_button(ui, t.t(if to { "wintools.enable" } else { "wintools.disable" }), &name, !busy && up) {
                                ask = Some((format!("{name}\n\n{desc}"), Act::Feature(id, to)));
                            }
                        }
                        ui.label(RichText::new(t.t(label)).color(c));
                    });
                });
                ui.add_space(4.0);
            }
        });
        ui::card(ui, |ui| {
            ui::section(ui, t.t("wintools.panels.title"));
            ui::help(ui, t.t("wintools.panels.help"));
            ui.horizontal_wrapped(|ui| {
                for (id, _, _) in &cat.panels {
                    if ui::button(ui, t.t(&format!("wintools.panel.{id}")), true).clicked() && let Err(e) = wintools::open_panel(id) {
                        self.lines = vec![(t.t(&format!("wintools.panel.{id}")).into(), Err(e))];
                    }
                }
            });
        });
        if let Some((text, a)) = ask {
            self.ask = Some(Ask { question: t.t("wintools.confirm").into(), text, go: t.t("wintools.confirmYes").into(), acts: vec![a] });
        }
    }

    fn defender(&mut self, ui: &mut Ui, t: &I18n) {
        let (busy, up) = (self.work.running(), sys::elevated());
        let state = self.defender.get(ui.ctx(), defender::status).cloned();
        ui::card(ui, |ui| {
            ui::section(ui, t.t("optimizer.audit.defender.title"));
            ui::help(ui, t.t("optimizer.audit.defender.desc"));
            ui.add_space(4.0);
            let s = match state {
                None => return drop(dh_core::ui::spinner(ui)),
                Some(Err(e)) => return ui::notice(ui, P.bad, &format!("{}: {}", t.t("optimizer.audit.defender.loadFail"), why(t, &e))),
                Some(Ok(s)) => s.clone(),
            };
            let unknown = "--".to_string();
            ui::facts(ui, "defender", &[
                (t.t("optimizer.audit.defender.rtTitle").into(), s.realtime.map_or(unknown.clone(), |v| if v { t.tx("Ligada", "On") } else { t.tx("Desligada", "Off") }.into())),
                (t.tx("Proteção contra Violações", "Tamper Protection").into(), s.tamper.map_or(unknown, |v| if v { t.tx("Ligada", "On") } else { t.tx("Desligada", "Off") }.into())),
                (t.tx("Serviço do Defender", "Defender service").into(), if s.running { t.tx("Em execução", "Running") } else { t.tx("Parado", "Stopped") }.into()),
                (t.tx("Política", "Policy").into(), t.t(if s.policy { "optimizer.audit.defender.policyOn" } else { "optimizer.audit.defender.policyOff" }).into()),
            ]);
            let aside = s.realtime != Some(true) && !s.other.is_empty();
            if aside {
                ui::notice(ui, P.muted, &format!("{} {}. {}", t.tx("Quem protege este PC agora é", "This PC is now protected by"), s.other, t.tx("Com ele ativo, o Windows mantém o Defender de lado; para usar o Defender, desinstale o outro.", "While it is on, Windows keeps Defender aside; to use Defender, uninstall the other one.")));
            }
            if s.realtime == Some(true) && s.tamper != Some(false) {
                ui::notice(ui, P.warn, t.t("optimizer.audit.defender.tamperHelp"));
            }
            ui.horizontal_wrapped(|ui| {
                if s.removed {
                    if ui::primary(ui, t.tx("Restaurar o Microsoft Defender", "Restore Microsoft Defender"), !busy && up && self.data.is_some()).clicked() {
                        self.ask = Some(Ask {
                            question: t.tx("Trazer o Microsoft Defender de volta?", "Bring Microsoft Defender back?").into(),
                            text: t.tx("Esta imagem do DarkOS veio com o Defender desligado. Os serviços e as políticas dele voltam ao padrão do Windows e a proteção começa depois de reiniciar.", "This DarkOS image shipped with Defender switched off. Its services and policies return to the Windows default and protection starts after a restart.").into(),
                            go: t.t("optimizer.audit.revertAll.go").into(),
                            acts: vec![Act::DefenderImage],
                        });
                    }
                } else if s.realtime == Some(true) {
                    if ui::danger(ui, t.t("optimizer.audit.defender.disableBtn"), !busy && up && defender::refuses(&s, false).is_none()).clicked() {
                        self.ask = Some(Ask { question: t.t("optimizer.audit.defender.confirmTitle").into(), text: t.t("optimizer.audit.defender.confirmBody").into(), go: t.t("optimizer.audit.defender.disableBtn").into(), acts: vec![Act::Defender(false)] });
                    }
                } else if ui::primary(ui, t.t("optimizer.audit.defender.enableBtn"), !busy && up && !aside).clicked() {
                    self.start(ui.ctx(), t, vec![Act::Defender(true)]);
                }
                if ui::button(ui, t.t("optimizer.audit.defender.openSecurity"), true).clicked() && !sys::open_settings("windowsdefender://threatsettings") {
                    self.lines = vec![(t.t("optimizer.audit.defender.tamperFail").into(), Err(String::new()))];
                }
            });
        });
    }
}

fn rows(ui: &mut Ui, list: &[(String, String, String)], t: &I18n) {
    for (on, before, after) in list {
        ui.add(egui::Label::new(RichText::new(on).font(theme::mono(11.5)).color(P.muted)).wrap());
        ui.label(RichText::new(format!("{} {before}   {} {after}", t.tx("antes:", "before:"), t.tx("agora:", "now:"))).font(theme::mono(11.5)));
    }
}

#[expect(clippy::too_many_arguments)]
fn row(ui: &mut Ui, t: &I18n, i: &Item, d: &Loaded, picked: &mut BTreeSet<String>, busy: bool, up: bool, want: &mut Vec<Act>) {
    let title = i.title(t);
    let s = d.status.get(&i.id);
    let state = s.map(|s| &s.state);
    let may = !busy && (up || !i.admin);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let mut on = picked.contains(&i.id);
        if !i.action {
            let r = ui.add_enabled(state != Some(&State::Absent), dh_core::ui::Check::new(&mut on, ""));
            r.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, format!("{} {title}", t.tx("Selecionar", "Select"))));
            if r.changed() {
                if on { picked.insert(i.id.clone()) } else { picked.remove(&i.id) };
            }
        }
        ui.label(RichText::new(&title).font(theme::medium(13.5)).color(P.strong));
        match i.risk {
            Risk::Safe => {}
            Risk::Moderate => badge(ui, t.t("optimizer.audit.risk.moderate"), P.warn),
            Risk::Advanced => badge(ui, t.t("optimizer.audit.risk.advanced"), P.bad),
        }
        if i.security {
            badge(ui, t.t("optimizer.audit.badge.security"), P.bad);
        }
        if i.reboot {
            badge(ui, t.t("optimizer.audit.badge.reboot"), P.soft);
        }
        if i.admin && !up {
            badge(ui, t.t("optimizer.audit.badge.admin"), P.soft);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let Some(s) = s else { return drop(ui.label(RichText::new(t.t("optimizer.audit.badge.checking")).color(P.muted))) };
            if i.action {
                if act_button(ui, t.t("optimizer.audit.run"), &title, may) {
                    want.push(Act::Item(i.id.clone()));
                }
                return;
            }
            if s.ours && act_button(ui, t.tx("Desfazer", "Undo"), &title, may) {
                want.push(Act::Undo(i.id.clone()));
            }
            if s.state == State::On && !s.ours && s.by.is_none() && s.usual && act_button(ui, t.tx("Voltar ao padrão", "Back to default"), &title, may) {
                want.push(Act::Reset(i.id.clone()));
            }
            if matches!(s.state, State::Off | State::Partial(..)) && act_button(ui, t.t("optimizer.audit.activate"), &title, may) {
                want.push(Act::Item(i.id.clone()));
            }
            let (c, text) = match &s.state {
                State::On => (P.ok, s.by.as_ref().map_or(t.tx("Ativo", "On").into(), |o| format!("{} {}", t.tx("Ativo por", "On through"), owner_name(d.engine, o, t)))),
                State::Partial(a, b) => (P.warn, format!("{} {a}/{b}", t.t("optimizer.audit.badge.partial"))),
                State::Off => (P.muted, t.tx("Não aplicado", "Not applied").into()),
                State::Unknown(e) if e.is_empty() => (P.muted, t.t("optimizer.audit.badge.checking").into()),
                State::Unknown(e) if e == "administrator" => (P.muted, t.tx("Só com administrador", "Administrator only").into()),
                State::Unknown(_) => (P.warn, t.t("optimizer.audit.badge.unknown").into()),
                State::Absent => (P.muted, t.tx("Não se aplica a este PC", "Does not apply to this PC").into()),
                State::Action => return,
            };
            // no room in a small window: the button says the same
            if s.state == State::Off && ui.available_width() < 84.0 {
                return;
            }
            let r = ui.add(egui::Label::new(RichText::new(text).color(c)).truncate());
            if let State::Unknown(e) = &s.state && !e.is_empty() {
                r.on_hover_text(why(t, e));
            }
        });
    });
    ui.indent(&i.id, |ui| {
        ui::help(ui, &i.desc(t));
        let w = i.warning(t);
        if !w.is_empty() {
            ui.label(RichText::new(w).size(12.0).color(P.warn));
        }
        if let Some(a) = d.applied.iter().find(|a| a.owner == i.id) {
            dh_core::ui::fold(RichText::new(t.t("optui.details.show")).size(12.0)).id_salt(("details", &i.id)).show(ui, |ui| rows(ui, &a.rows, t));
        }
    });
}

impl Page for OptimizerPage {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        self.poll(ui, t);
        ui::title(ui, t.t("optimizer.title"), t.tx("Cada ajuste é conferido no Windows depois de aplicado e pode ser desfeito, menos onde o próprio ajuste avisa.", "Each tweak is checked in Windows after it is applied and can be undone, except where the tweak itself says so."));
        let mut tab = self.tab;
        ui::tabs(ui, &mut tab, &[
            (Tab::Tweaks, t.t("optimizer.tabTweaks")),
            (Tab::Gpu, t.t("optimizer.tabGpu")),
            (Tab::Network, t.t("optimizer.tabNetwork")),
            (Tab::Priority, t.t("optimizer.tabPriority")),
            (Tab::Programs, t.t("optimizer.tabUninstaller")),
            (Tab::Apps, t.t("optimizer.audit.tabDebloat")),
            (Tab::Windows, "Windows"),
            (Tab::Defender, t.t("optimizer.audit.tabDefender")),
            (Tab::Startup, t.t("optimizer.audit.tabStartup")),
        ]);
        if tab == Tab::Startup {
            // it has a page of its own
            *cx.go = Some("startup");
        } else if tab != self.tab {
            self.tab = tab;
            self.query.clear();
        }
        cx.sensors.want_procs.store(self.tab == Tab::Priority, std::sync::atomic::Ordering::Relaxed);
        ui::admin_gate(ui, t, ID);
        if let Some(d) = &self.data {
            if d.engine.broken {
                ui::notice(ui, P.warn, t.tx("O registro do que o DarkHub mudou estava danificado e foi guardado à parte. O que foi aplicado antes dele não pode ser desfeito por aqui; use um ponto de restauração.", "The record of what DarkHub changed was damaged and was set aside. What was applied before it cannot be undone here; use a restore point."));
            }
            if d.engine.other_open {
                ui::notice(ui, P.warn, t.tx("Outra janela do DarkHub está aberta. Feche-a e abra o DarkHub de novo para mudar algo aqui.", "Another DarkHub window is open. Close it and open DarkHub again to change anything here."));
            }
        }
        self.results(ui, t);
        if self.data.is_none() && !matches!(self.tab, Tab::Priority | Tab::Programs | Tab::Defender) {
            ui.horizontal(|ui| (dh_core::ui::spinner(ui), ui.label(t.tx("Lendo o estado deste Windows...", "Reading the state of this Windows..."))));
            return;
        }
        match self.tab {
            Tab::Tweaks | Tab::Startup => self.tweaks(ui, t),
            Tab::Gpu => self.gpu(ui, cx),
            Tab::Network => self.network(ui, t),
            Tab::Priority => self.priority(ui, cx),
            Tab::Programs => self.programs(ui, t),
            Tab::Apps => self.debloat(ui, t),
            Tab::Windows => self.windows(ui, t),
            Tab::Defender => self.defender(ui, t),
        }
    }

    fn hidden(&mut self, cx: &mut Cx) {
        cx.sensors.want_procs.store(false, std::sync::atomic::Ordering::Relaxed);
        self.stale = true; // Windows can change meanwhile
    }

    fn open_tab(&mut self, tab: &str) {
        self.tab = match tab {
            "gpu" => Tab::Gpu,
            "network" | "dns" => Tab::Network,
            "priority" => Tab::Priority,
            "uninstaller" | "programs" => Tab::Programs,
            "debloat" | "apps" => Tab::Apps,
            "windows" => Tab::Windows,
            "defender" => Tab::Defender,
            _ => Tab::Tweaks,
        };
        if let Some(g) = Goal::ALL.into_iter().find(|g| g.key().strip_prefix("optui.goal.") == Some(tab)).filter(|_| self.tab == Tab::Tweaks) {
            self.goal = Some(g);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::tests::{Dir, Fake};
    use dh_core::i18n::Lang;
    use egui_kittest::{Harness, kittest::Queryable};

    /// The page on a pretend Windows: search, switch on, see it in the list, undo, and everything is as before.
    #[test]
    fn apply_and_undo_through_the_screen() {
        static ENGINE: std::sync::OnceLock<&'static Engine> = std::sync::OnceLock::new();
        let dir = Dir::new("page");
        let f = Fake::new(26100);
        assert!(ENGINE.set(Box::leak(Box::new(dir.engine(&f)))).is_ok());
        let before = f.w.lock().unwrap().clone();
        let page = OptimizerPage { source: || ENGINE.get().unwrap(), ..Default::default() };
        let t = I18n::new(Lang::Pt);
        let sensors = dh_core::sensors::Sensors::start(|| {});
        let mut ready = false;
        let mut h = Harness::builder().with_size(egui::vec2(1100.0, 1400.0)).build_ui_state(|ui, page: &mut OptimizerPage| {
            if !ready {
                egui_extras::install_image_loaders(ui.ctx());
                theme::install(ui.ctx());
                ready = true;
            }
            egui::ScrollArea::vertical().show(ui, |ui| page.show(ui, &mut Cx { t: &t, sensors: &sensors, go: &mut None }));
        }, page);
        let title = ENGINE.get().unwrap().cat.get("tweak:showFileExtensions").unwrap().title(&I18n::new(Lang::Pt));
        fn wait(h: &mut Harness<OptimizerPage>, label: &str) {
            for _ in 0..200 {
                h.step();
                if h.query_by_label(label).is_some() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            panic!("never showed: {label}");
        }
        wait(&mut h, "Aplicar essenciais");
        h.state_mut().query = title.clone();
        let (on, off) = (format!("Ativar: {title}"), format!("Desfazer: {title}"));
        wait(&mut h, &on);
        h.get_by_label(&on).click();
        wait(&mut h, &off);
        assert_ne!(*f.w.lock().unwrap(), before);
        h.get_by_label(&off).click();
        wait(&mut h, &on);
        assert_eq!(*f.w.lock().unwrap(), before);
        // the recommended set shows what it will do first, and "Cancel" does nothing
        h.state_mut().query.clear();
        h.step();
        h.get_by_label("Aplicar essenciais").click();
        wait(&mut h, "Cancelar");
        h.get_by_label("Cancelar").click();
        h.step();
        h.step();
        assert!(h.state().ask.is_none() && !h.state().work.running());
        assert_eq!(*f.w.lock().unwrap(), before);
    }

    #[test]
    fn values_and_placeholders_read_well() {
        let t = I18n::new(Lang::En);
        assert_eq!(fill("{a} of {b}", &[("a", "1"), ("b", "2")]), "1 of 2");
        assert_eq!(show_val(Some(&Val::Reg { kind: 4, data: vec![1, 1, 0, 0] }), &t), "257");
        assert_eq!(show_val(Some(&Val::Reg { kind: 1, data: vec![b'a', 0, 0, 0] }), &t), "a");
        assert_eq!(show_val(None, &t), "did not exist");
    }
}
