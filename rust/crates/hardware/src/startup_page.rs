use crate::startup::{self, Boots, Care, Change, Item, Kind, Refused, list};
use dh_core::Cx;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use eframe::egui::{self, RichText, Ui};

/// The items, whether the Task Scheduler could be read, and the changes made here.
type Loaded = ((Vec<Item>, bool), Vec<Change>);
#[derive(Default)]
pub struct Page {
    items: Option<Loaded>,
    job: Job<Loaded>,
    boots: Option<Result<Boots, String>>,
    boots_job: Job<Result<Boots, String>>,
    change: Job<Result<bool, Refused>>,
    /// The last change found the item already that way.
    already: bool,
    asking: Option<(Item, Care)>,
    tab: u8,
    show_system: bool,
    find: String,
    error: Option<Refused>,
}

fn seconds(t: &I18n, ms: Option<f64>) -> String {
    ms.map_or("--".into(), |v| format!("{} s", t.num(v / 1000.0, 1)))
}
pub fn day(t: &I18n, ms: i64) -> String {
    let f = if t.lang == dh_core::i18n::Lang::Pt { "%d/%m/%Y %H:%M" } else { "%Y-%m-%d %H:%M" };
    chrono::DateTime::from_timestamp_millis(ms).map_or("--".into(), |d| d.with_timezone(&chrono::Local).format(f).to_string())
}

impl Page {
    fn switch(&mut self, ctx: &egui::Context, i: &Item, on: bool) {
        (self.error, self.already) = (None, false);
        let (kind, machine, sub, key) = i.id();
        self.change.start(ctx, move || startup::set(kind, machine, sub, &key, on));
    }
}

impl dh_core::Page for Page {
    fn open_tab(&mut self, t: &str) {
        self.tab = match t {
            "tasks" => 1,
            "services" => 2,
            "history" => 3,
            _ => return,
        };
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let ctx = ui.ctx().clone();
        let load = || (list(), startup::history());
        ui::title(ui, t.t("nav.startup"), t.t("boot.subtitle"));
        if self.items.is_none() && !self.job.running() {
            self.job.start(&ctx, load);
        }
        if let Some(r) = self.job.poll() {
            self.items = Some(r.unwrap_or_default());
        }
        if dh_core::sys::elevated() && self.boots.is_none() && !self.boots_job.running() {
            self.boots_job.start(&ctx, startup::boots);
        }
        if let Some(r) = self.boots_job.poll() {
            self.boots = Some(r.unwrap_or(Err(String::new())));
        }
        if let Some(r) = self.change.poll() {
            let r = r.unwrap_or(Err(Refused::Failed(String::new())));
            self.already = r == Ok(false);
            self.error = r.err();
            self.job.start(&ctx, load);
        }
        let Some(((items, tasks_read), history)) = self.items.clone() else {
            dh_core::ui::spinner(ui);
            return;
        };

        ui::card(ui, |ui| {
            ui::section(ui, t.t("boot.boots"));
            match &self.boots {
                _ if !dh_core::sys::elevated() => {
                    ui::help(ui, t.t("boot.noEvents"));
                    ui::admin_gate(ui, t, "startup");
                }
                None => {
                    dh_core::ui::spinner(ui);
                }
                Some(Err(e)) => ui::notice(ui, P.bad, e),
                Some(Ok(b)) => match b.boots.first() {
                    None => {
                        ui::help(ui, t.t("boot.noBoots"));
                    }
                    Some(last) => {
                        ui.label(t.t("boot.lastBoot").replace("{s}", &seconds(t, last.total)).replace("{m}", &seconds(t, last.desktop)));
                        let top = b.boots.iter().filter_map(|b| b.total).fold(1.0, f64::max);
                        for b in b.boots.iter().take(8) {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(day(t, b.at)).font(theme::mono(11.5)).color(P.muted));
                                ui::bar(ui, (b.total.unwrap_or(0.0) / top) as f32, P.corona, 260.0);
                                ui.label(RichText::new(seconds(t, b.total)).font(theme::mono(11.5)));
                            });
                        }
                    }
                },
            }
        });

        let n = |k: &[Kind]| items.iter().filter(|i| k.contains(&i.kind)).count();
        let labels = [
            format!("{} ({})", t.t("boot.tab.apps"), n(&[Kind::Run, Kind::Folder, Kind::Store])),
            format!("{} ({})", t.t("boot.tab.tasks"), if tasks_read { n(&[Kind::Task]).to_string() } else { "--".into() }),
            format!("{} ({})", t.t("boot.tab.services"), n(&[Kind::Service])),
            format!("{} ({})", t.t("boot.history"), history.len()),
        ];
        ui::tabs(ui, &mut self.tab, &[(0, &labels[0]), (1, &labels[1]), (2, &labels[2]), (3, &labels[3])]);
        if let Some(e) = &self.error {
            let why = match e {
                Refused::Gone => t.tx("o item não está mais na inicialização.", "the item no longer starts with Windows."),
                Refused::Essential => t.tx("o Windows precisa deste serviço.", "Windows needs this service."),
                Refused::Failed(e) if e == "verify" => t.tx("o Windows aceitou, mas o item continua como estava. Outro programa pode estar mantendo.", "Windows accepted it, but the item stayed as it was. Another program may be keeping it."),
                Refused::Failed(e) => e,
            };
            ui::notice(ui, P.bad, &format!("{} {why}", t.tx("Não foi possível alterar:", "Could not change it:")));
        }
        if self.already {
            ui::help(ui, t.tx("Já está assim: nada precisou mudar.", "It is already that way: nothing had to change."));
        }
        let busy = self.change.running() || self.job.running();
        if self.tab == 3 {
            if history.is_empty() {
                ui::help(ui, t.t("boot.empty"));
            }
            let admin = dh_core::sys::elevated();
            if history.iter().any(Change::admin) {
                ui::admin_gate(ui, t, "startup");
            }
            for c in history.iter().take(50) {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let b = ui::button(ui, t.t("boot.undo"), !busy && (admin || !c.admin()));
                        b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, b.enabled(), format!("{} {}", t.t("boot.undo"), c.name)));
                        if b.clicked() {
                            (self.error, self.already) = (None, false);
                            let c = c.clone();
                            self.change.start(&ctx, move || startup::undo(&c));
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.label(RichText::new(day(t, c.at)).font(theme::mono(11.5)).color(P.muted));
                            ui.label(RichText::new(t.t(if c.to { "boot.enabled" } else { "boot.disabled" })).color(P.soft));
                            ui.add(egui::Label::new(&c.name).truncate());
                        });
                    });
                });
            }
            return;
        }
        ui.horizontal_wrapped(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.find).hint_text(t.t("boot.search")).desired_width(260.0).margin(8));
            crate::name(&r, egui::Role::TextInput, t.t("boot.search"));
            if ui::button(ui, t.t("boot.refresh"), !busy).clicked() {
                self.job.start(&ctx, load);
                self.boots = None;
            }
            if self.tab > 0 {
                dh_core::ui::check(ui, &mut self.show_system, t.t("boot.showMicrosoft"));
            }
        });
        match self.tab {
            1 if !dh_core::sys::elevated() => {
                ui::admin_gate(ui, t, "startup");
            }
            2 => {
                ui::help(ui, t.tx("Um serviço desligado aqui passa para manual: o Windows ainda o abre se algum programa precisar.", "A service turned off here becomes manual: Windows still starts it if a program needs it."));
                ui::admin_gate(ui, t, "startup");
            }
            _ => {}
        }
        let kinds: &[Kind] = match self.tab {
            0 => &[Kind::Run, Kind::Folder, Kind::Store],
            1 => &[Kind::Task],
            _ => &[Kind::Service],
        };
        let q = self.find.to_lowercase();
        let rows: Vec<&Item> = items.iter().filter(|i| kinds.contains(&i.kind) && (self.tab == 0 || self.show_system || !i.system || !i.enabled) && (q.is_empty() || format!("{} {} {}", i.name, i.key, i.command).to_lowercase().contains(&q))).collect();
        if self.tab == 1 && !tasks_read {
            ui::notice(ui, P.bad, t.tx("Não foi possível ler as tarefas: o Agendador de Tarefas do Windows não respondeu.", "The tasks could not be read: the Windows Task Scheduler did not answer."));
        } else if rows.is_empty() {
            ui::help(ui, t.t("boot.empty"));
        }
        let boots = self.boots.as_ref().and_then(|b| b.as_ref().ok()).cloned();
        for i in rows {
            ui::card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mut on = i.enabled;
                        if i.kind == Kind::Store {
                            let b = ui::button(ui, t.tx("Alterar no Windows", "Change in Windows"), true).on_hover_text(t.tx("App da Microsoft Store: quem liga e desliga é o próprio Windows, em Configurações > Aplicativos > Inicialização.", "Microsoft Store app: Windows itself switches it, in Settings > Apps > Startup."));
                            b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{} {}", t.tx("Alterar no Windows", "Change in Windows"), i.name)));
                            if b.clicked() {
                                dh_core::sys::open_settings("ms-settings:startupapps");
                            }
                            ui.label(RichText::new(if on { t.tx("Ligado", "On") } else { t.tx("Desligado", "Off") }).color(P.soft));
                        } else {
                            let r = ui.add_enabled(i.can_change() && !busy, dh_core::ui::Check::new(&mut on, if i.enabled { t.tx("Ligado", "On") } else { t.tx("Desligado", "Off") }));
                            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, i.can_change(), i.enabled, &i.name));
                            if r.changed() {
                                match i.care().filter(|_| !on) {
                                    Some(c) => self.asking = Some((i.clone(), c)),
                                    None => self.switch(&ctx, i, on),
                                }
                            }
                            if !i.can_change() {
                                r.on_disabled_hover_text(if i.essential() { t.tx("O Windows precisa deste serviço.", "Windows needs this service.") } else { t.tx("Vale para todos os usuários: abra o DarkHub como administrador para alterar.", "Applies to all users: open DarkHub as administrator to change it.") });
                            }
                        }
                        if let Some(b) = &boots {
                            match b.impact(&i.exe) {
                                Some(m) => {
                                    let c = if m.average >= 3000.0 { P.bad } else if m.average >= 1000.0 { P.warn } else { P.soft };
                                    ui.label(RichText::new(format!("+{}", seconds(t, Some(m.average)))).font(theme::mono(12.0)).color(c)).on_hover_text(t.t("boot.impactHelp").replace("{n}", &m.count.to_string()));
                                }
                                None if self.tab == 0 && i.kind != Kind::Store => {
                                    ui.label(RichText::new(t.t("boot.notMeasured")).size(11.5).color(P.muted));
                                }
                                None => {}
                            }
                        }
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                            ui.horizontal(|ui| {
                                ui.add(egui::Label::new(RichText::new(&i.name).font(theme::medium(13.0)).color(P.strong)).truncate()).on_hover_text(&i.key);
                                let mut tags = vec![];
                                if i.care() == Some(Care::Security) {
                                    tags.push(t.t("boot.security").to_string());
                                } else if i.system {
                                    tags.push("Windows".into());
                                }
                                if i.machine && self.tab == 0 {
                                    tags.push(t.t("boot.admin").into());
                                }
                                if let Some(d) = i.off_since {
                                    tags.push(t.t("boot.disabledAt").replace("{d}", &day(t, d)));
                                }
                                ui.label(RichText::new(tags.join(" · ")).size(11.5).color(P.muted));
                            });
                            ui.add(egui::Label::new(RichText::new(&i.command).font(theme::mono(11.5)).color(P.muted)).truncate());
                        });
                    });
                });
            });
        }
        if let Some((i, care)) = self.asking.clone() {
            let text = t.t(if care == Care::Security { "boot.confirmSecurity" } else { "boot.confirmSystem" }).replace("{name}", &i.name);
            if let Some(yes) = ui::confirm(&ctx, t, "startup care", &i.name, &text, t.tx("Desligar", "Turn off")) {
                self.asking = None;
                if yes {
                    self.switch(&ctx, &i, false);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{screen, wait};
    use dh_core::i18n::Lang;
    use egui_kittest::kittest::Queryable;
    #[test]
    fn asks_before_turning_off_security() {
        let i = Item { kind: Kind::Run, name: "Malwarebytes".into(), key: "Malwarebytes".into(), command: r"C:\m\mbam.exe".into(), exe: r"C:\m\mbam.exe".into(), off_since: None, enabled: true, machine: false, sub: "Run", system: false };
        let off = Item { name: "Discord".into(), enabled: false, off_since: Some(1_700_000_000_000), ..i.clone() };
        let store = Item { kind: Kind::Store, name: "Terminal".into(), key: r"Terminal_x\Start".into(), ..off.clone() };
        for lang in [Lang::Pt, Lang::En] {
            let mut h = screen(Page { items: Some(((vec![i.clone(), off.clone(), store.clone()], false), vec![])), ..Default::default() }, lang);
            h.run_steps(3);
            h.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Malwarebytes").click();
            // the question comes first; nothing is written by this test
            wait(&mut h, if lang == Lang::Pt { "Desligar" } else { "Turn off" });
            assert!(h.state().asking.is_some() && !h.state().change.running());
            assert!(h.query_all_by_label_contains(if lang == Lang::Pt { "Alterar no Windows" } else { "Change in Windows" }).next().is_some());
            for tab in 1..4 {
                h.state_mut().asking = None;
                h.state_mut().tab = tab;
                h.run_steps(2);
                assert!(tab != 1 || h.query_all_by_label_contains(if lang == Lang::Pt { "Não foi possível ler as tarefas" } else { "could not be read" }).next().is_some());
            }
        }
    }
}
