//! The other parts of the page: the data of the browsers, the registry, the downloaded list and how files are deleted.
use super::*;
use engine::{Backup, Db};

/// What the work on the registry gave back.
pub enum Reg {
    /// The ones that were asked for, how many went, why the others did not, and the backups with the new one.
    Removed(BTreeSet<String>, usize, Vec<(String, String)>, Files),
    Read(Reading),
    Restored,
}

fn date(t: &I18n, at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at).map_or("--".into(), |d| d.with_timezone(&chrono::Local).format(t.tx("%d/%m/%Y %H:%M", "%Y-%m-%d %H:%M")).to_string())
}
/// The engine names in Portuguese the groups that the list only numbers.
fn group<'a>(t: &'a I18n, name: &'a str) -> &'a str {
    match name {
        "Aplicativos" => t.tx("Aplicativos", "Applications"),
        "Multimídia" => t.tx("Multimídia", "Multimedia"),
        "Utilitários" => t.tx("Utilitários", "Utilities"),
        "Navegadores" => t.tx("Navegadores", "Browsers"),
        "Outros" => t.tx("Outros", "Others"),
        _ => name,
    }
}

impl Page {
    pub fn parts_arrived(&mut self, t: &I18n) {
        if let Some(r) = self.list.poll() {
            match r.unwrap_or_else(|()| Err(died(t))) {
                Ok((files, l, refused)) => {
                    self.said = Some((Tab::List, if files.list.is_some() { t.tx("Lista atualizada", "List updated") } else { t.tx("Lista removida", "List removed") }.into()));
                    self.files = Some(files);
                    // the rules may be others: what was counted with the old ones is worth nothing
                    self.found.retain(|id, _| id.starts_with("dh:"));
                    self.listed(l, refused);
                    self.queue = self.chosen.iter().filter(|c| c.starts_with("w2:")).cloned().collect();
                }
                Err(e) => self.error = Some((Tab::List, e)),
            }
        }
        if let Some(r) = self.compact.poll() {
            match r.unwrap_or_else(|()| Err(died(t))) {
                // only the browsers that were asked: the others stay as they were
                Ok(l) if self.compacted => for d in self.dbs.iter_mut().flatten() {
                    if let Some(n) = l.iter().find(|n| n.path == d.path) {
                        d.clone_from(n);
                    }
                }
                Ok(l) => self.dbs = Some(l),
                Err(e) => self.error = Some((Tab::Browsers, format!("{} {e}", t.t("cleaner.vacuumFail")))),
            }
        }
        if let Some(r) = self.scan.poll() {
            match r.unwrap_or_else(|()| Err(died(t))) {
                Ok(l) => {
                    self.remove = l.iter().map(|d| d.id.clone()).collect();
                    self.dead = Some(l);
                }
                Err(e) => self.error = Some((Tab::Registry, format!("{} {e}", t.t("cleaner.regFail")))),
            }
        }
        if let Some(r) = self.reg.poll() {
            match r.unwrap_or_else(|()| Err(died(t))) {
                Ok(Reg::Removed(asked, gone, failed, files)) => {
                    (self.gone, self.files) = (gone as u64, Some(files));
                    let stays = |id: &String| !asked.contains(id) || failed.iter().any(|f| f.0 == *id);
                    self.remove.retain(stays);
                    if let Some(l) = &mut self.dead {
                        l.retain(|x| stays(&x.id));
                    }
                    if gone == 0 && failed.is_empty() {
                        self.said = Some((Tab::Registry, t.tx("Estas entradas já não estavam mais no registro", "These entries were no longer in the registry").into()));
                    }
                    if let Some((_, e)) = failed.first() {
                        self.error = Some((Tab::Registry, format!("{}: {e}", many(t, failed.len() as u64, t.tx("{n} entrada não saiu", "{n} entry was not removed"), t.tx("{n} entradas não saíram", "{n} entries were not removed")))));
                    }
                }
                Ok(Reg::Read(r)) => self.ask = Some(Ask::Restore(r)),
                Ok(Reg::Restored) => {
                    (self.dead, self.gone) = (None, 0);
                    self.said = Some((Tab::Registry, t.tx("O backup voltou para o registro", "The backup is back in the registry").into()));
                }
                Err(e) => self.error = Some((Tab::Registry, e)),
            }
        }
    }
    fn failed(&self, tab: Tab) -> bool {
        self.error.as_ref().is_some_and(|e| e.0 == tab)
    }

    // ----------------------------------------------------------------- browsers

    pub fn look_at_browsers(&mut self, ctx: &egui::Context, apply: bool) {
        (self.compacted, self.error) = (apply, None);
        let at = self.at.clone();
        let which: Vec<&str> = BROWSERS.iter().map(|b| b.0).filter(|b| !apply || !self.off.contains(b)).collect();
        let busy = apply.then(|| proc::Busy::new("a compactação dos dados dos navegadores", "compacting the browser data"));
        self.compact.start(ctx, move || {
            let _busy = busy;
            engine::compact(&at, &which, apply)
        });
    }

    pub fn browsers(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        // back from closing the browser that was in the way
        let back = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(true)))) && self.dbs.iter().flatten().any(|d| d.state == Db::InUse);
        if !self.compact.running() && (back || self.dbs.is_none() && !self.failed(Tab::Browsers)) {
            self.look_at_browsers(&ctx, false);
        }
        let Some(dbs) = &self.dbs else {
            if !self.failed(Tab::Browsers) {
                ui::skeleton(ui, vec2(ui.available_width(), 124.0));
                ui.add_space(8.0);
                ui::grid(ui, 300.0, 3, |ui, _| _ = ui::skeleton(ui, vec2(ui.available_width(), 62.0)));
            }
            return;
        };
        if dbs.is_empty() {
            return ui::empty(ui, "Globe", t.tx("Nenhum navegador para compactar", "No browser to compact"), t.t("cleaner.noDbs"), |_| {});
        }
        let sum = |state: Db| dbs.iter().filter(|d| d.state == state && !self.off.contains(&*d.browser)).map(|d| d.free).sum::<u64>();
        let (free, saved) = (sum(Db::Ready), sum(Db::Compacted));
        let left = t.tx("Histórico, cookies e formulários continuam iguais, só ocupam menos", "History, cookies and forms stay the same, they just take less space");
        let b = if self.compacted && !self.compact.running() && saved > 0 {
            Banner { icon: "CheckCircle2", tint: Some(P.ok), label: t.tx("Compactado", "Compacted").into(), big: format!("{} {}", t.bytes(saved as f64), t.tx("a menos", "less")), line: left.into(), ..Default::default() }
        } else {
            Banner { icon: "Globe", label: t.tx("Espaço vazio nos dados", "Empty space in the data").into(), big: t.bytes(free as f64), line: left.into(), ..Default::default() }
        };
        let mut go = false;
        b.show(ui, |ui| {
            if self.compact.running() {
                ui::spinner(ui);
                return;
            }
            go = ui::go(ui, "Archive", t.t("cleaner.vacuum"), free > 0).on_disabled_hover_text(t.tx("Não há espaço vazio para tirar", "There is no empty space to take out")).clicked();
            ui::tip(ui, &format!("{} {}", t.t("cleaner.vacuumHelp"), t.tx("Cada arquivo passa por uma verificação antes; se ela falhar, ele fica como está.", "Each file is checked first; if that fails, it stays as it is.")));
        });
        ui.add_space(8.0);
        let all: Vec<_> = BROWSERS.iter().map(|(id, name)| (*id, *name, dbs.iter().filter(|d| d.browser == *id).collect::<Vec<_>>())).filter(|x| !x.2.is_empty()).collect();
        let mut click = None;
        ui::grid(ui, 300.0, all.len().max(3), |ui, i| {
            let Some((id, name, l)) = all.get(i) else { return };
            let has = |s: Db| l.iter().any(|d| d.state == s);
            let (bytes, free): (u64, u64) = l.iter().filter(|d| d.state != Db::InUse).fold((0, 0), |s, d| (s.0 + d.bytes, s.1 + d.free));
            let (value, line, color) = if has(Db::InUse) {
                (String::new(), t.tx("Está aberto: feche para compactar", "It is open: close it to compact").to_string(), P.warn)
            } else if has(Db::Broken) || has(Db::Failed) {
                let n = l.iter().filter(|d| matches!(d.state, Db::Broken | Db::Failed)).count() as u64;
                (t.bytes(free as f64), many(t, n, t.tx("{n} arquivo com erro: veja abaixo", "{n} file with an error: see below"), t.tx("{n} arquivos com erro: veja abaixo", "{n} files with errors: see below")), P.warn)
            } else if has(Db::Compacted) {
                (t.bytes(free as f64), t.tx("a menos", "less").into(), P.muted)
            } else {
                (t.bytes(free as f64), format!("{} {}", t.tx("vazios de", "empty of"), t.bytes(bytes as f64)), P.muted)
            };
            let on = !self.off.contains(id);
            if (Tick { icon: "Globe", tint: P.sky, name, value: &value, line: &line, color, on, ..Default::default() }).show(ui).0.clicked() {
                click = Some((*id, on));
            }
        });
        ui.add_space(4.0);
        ui::fold(many(t, dbs.len() as u64, t.tx("Ver o arquivo", "See the file"), t.tx("Ver os {n} arquivos", "See the {n} files"))).id_salt("dbs").show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for d in dbs {
                let name = d.path.file_name().unwrap_or_default().to_string_lossy();
                let r = ui::row(ui, &d.path, &name, false, 40.0, |ui| {
                    ui::at_right(ui, |ui| {
                        let (key, color) = match d.state { Db::Ready => ("ok", P.soft), Db::Compacted => ("vacuumed", P.ok), Db::InUse => ("inUse", P.warn), Db::Broken => ("corrupt", P.bad), Db::Failed => ("error", P.bad) };
                        ui::badge(ui, t.t(&format!("cleaner.db.{key}")), color);
                        ui.add_space(8.0);
                        ui.label(RichText::new(format!("{} / {}", t.bytes(d.free as f64), t.bytes(d.bytes as f64))).font(theme::mono(12.0)).color(P.soft));
                    });
                    ui::lines(ui, &name, &format!("{} ({})", BROWSERS.iter().find(|b| b.0 == d.browser).map_or(&*d.browser, |b| b.1), d.profile));
                });
                if r.on_hover_text(if d.error.is_empty() { d.path.to_string_lossy() } else { (&*d.error).into() }).clicked() {
                    sys::show_in_folder(&d.path);
                }
            }
        });
        if let Some((id, on)) = click {
            if on { self.off.insert(id); } else { self.off.remove(id); }
        }
        if go {
            self.ask = Some(Ask::Compact);
        }
    }

    // ----------------------------------------------------------------- registry

    pub fn scan_registry(&mut self, ctx: &egui::Context) {
        (self.gone, self.error) = (0, None);
        let at = self.at.clone();
        self.scan.start(ctx, move || engine::reg_scan(&at));
    }

    pub fn registry(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        let busy = self.scan.running() || self.reg.running();
        if self.dead.is_none() && !busy && !self.failed(Tab::Registry) {
            self.scan_registry(&ctx);
        }
        let backups = self.files.as_ref().map_or(&[][..], |f| &f.backups);
        let entries = |n: u64| many(t, n, t.tx("{n} entrada", "{n} entry"), t.tx("{n} entradas", "{n} entries"));
        let b = match &self.dead {
            _ if self.gone > 0 => Banner { icon: "CheckCircle2", tint: Some(P.ok), label: t.tx("Registro limpo", "Registry cleaned").into(), big: many(t, self.gone, t.tx("{n} entrada removida", "{n} entry removed"), t.tx("{n} entradas removidas", "{n} entries removed")), line: t.tx("Um backup delas ficou guardado", "A backup of them was kept").into(), ..Default::default() },
            None => Banner { icon: "Layers", label: t.tx("Sobras de programas removidos", "Left over from removed programs").into(), big: if busy { t.tx("Procurando", "Looking") } else { "--" }.into(), line: t.tx("Só leitura: nada muda agora", "Only reading: nothing changes now").into(), ..Default::default() },
            Some(l) if l.is_empty() => Banner { icon: "CheckCircle2", tint: Some(P.ok), label: t.tx("Registro", "Registry").into(), big: t.tx("Nada sobrando", "Nothing left over").into(), line: t.tx("Nenhuma entrada aponta para um arquivo que sumiu", "No entry points to a file that is gone").into(), ..Default::default() },
            Some(l) => Banner { icon: "Layers", label: t.tx("Sobras de programas removidos", "Left over from removed programs").into(), big: entries(l.len() as u64), line: t.tx("Apontam para arquivos que não existem mais neste PC", "They point to files that no longer exist on this PC").into(), ..Default::default() },
        };
        let mut read: Option<Backup> = None;
        b.show(ui, |ui| {
            if busy {
                ui::spinner(ui);
            } else if self.gone > 0 && let Some(b) = backups.first() && ui::act(ui, "Undo2", t.tx("Desfazer", "Undo"), true).clicked() {
                read = Some(b.clone());
            }
            ui::tip(ui, t.t("cleaner.regHelp"));
        });
        ui.add_space(6.0);
        if !backups.is_empty() {
            ui::fold(format!("Backups ({})", backups.len())).id_salt("backups").show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for b in backups {
                    ui.horizontal(|ui| {
                        ui.set_min_height(34.0);
                        ui::at_right(ui, |ui| {
                            if ui::small(ui, t.t("cleaner.restore")).clicked() && !busy {
                                read = Some(b.clone());
                            }
                        });
                        ui::icon(ui, "History", 16.0, P.muted);
                        ui.add_space(4.0);
                        ui::lines(ui, &date(t, b.at), &b.name);
                    });
                }
                if ui::act(ui, "FolderOpen", t.t("cleaner.openFolder"), true).clicked() {
                    sys::open_folder(&self.at.shown());
                }
            });
        }
        if let Some(b) = read {
            (self.error, self.said) = (None, None);
            let t = t.clone();
            self.reg.start(&ctx, move || engine::read_backup(b, &t).map(Reg::Read));
        }
        let Some(l) = &self.dead else {
            if busy {
                ui::waiting(ui, t, None, 5, 44.0);
            }
            return;
        };
        if l.is_empty() {
            return;
        }
        ui.add_space(6.0);
        let all = self.remove.len() == l.len();
        let mut every = false;
        ui.horizontal(|ui| {
            every = ui::at_right(ui, |ui| ui::small(ui, RichText::new(if all { t.tx("Desmarcar", "Clear") } else { t.tx("Marcar todas", "Tick all") }).size(12.0)).clicked());
            ui.label(RichText::new(t.tx("O que sobrou", "What is left over")).font(theme::semibold(14.5)).color(P.strong));
        });
        let mut click = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for d in l {
                let on = self.remove.contains(&d.id);
                let key = format!("cleaner.kind.{}", d.kind);
                let kind = t.t(&key);
                let r = ui::row(ui, &d.id, &d.name, false, 44.0, |ui| {
                    ui::at_right(ui, |ui| ui::badge(ui, match d.kind { "shared" => t.tx("componente", "component"), "appPath" => t.tx("atalho", "shortcut"), _ => t.tx("inicialização", "startup") }, P.soft));
                    tick(ui, on);
                    ui::lines(ui, &d.name, &format!("{} {}", t.tx("Não existe:", "Missing:"), d.missing));
                });
                r.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, format!("{}. {kind}. {}", d.name, d.missing)));
                if r.on_hover_text(format!("{kind}\n{}", d.key)).clicked() {
                    click = Some(d.id.clone());
                }
            }
        });
        if every {
            self.remove = if all { BTreeSet::new() } else { l.iter().map(|d| d.id.clone()).collect() };
        }
        if let Some(id) = click && !self.remove.remove(&id) {
            self.remove.insert(id);
        }
        ui::dock(ui, "registry", |ui| {
            let n = self.remove.len() as u64;
            ui::at_right(ui, |ui| {
                if ui::risk(ui, "Trash2", t.tx("Remover", "Remove"), n > 0 && !busy).on_disabled_hover_text(t.tx("Marque o que você quer remover", "Tick what you want to remove")).clicked() {
                    self.ask = Some(Ask::Registry);
                }
            });
            ui::icon(ui, "Layers", 18.0, ui::here(ui.ctx()).tint);
            ui.add_space(6.0);
            ui.label(RichText::new(entries(n)).font(theme::display(17.0)).color(P.strong));
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(t.tx("Um backup é salvo e conferido antes", "A backup is saved and checked first")).size(12.5).color(P.muted)).truncate());
        });
    }

    // ----------------------------------------------------------------- the downloaded list

    fn change(&mut self, ctx: &egui::Context, t: &I18n, what: fn(&Places, &I18n) -> Result<(), String>) {
        (self.error, self.said) = (None, None);
        let (at, t) = (self.at.clone(), t.clone());
        self.list.start(ctx, move || {
            what(&at, &t)?;
            let files = Files::read(&at);
            let (l, refused) = if files.list.is_some() { engine::programs(&at, &Watch::default())? } else { Default::default() };
            Ok((files, l, refused))
        });
    }

    pub fn programs(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        let busy = self.list.running();
        let Some(files) = &self.files else {
            ui::waiting(ui, t, None, 6, 44.0);
            return;
        };
        let Some(list) = &files.list else {
            let (theirs, mut what) = (files.theirs, None::<fn(&Places, &I18n) -> _>);
            ui.add_space(24.0);
            ui::empty(ui, "Package", t.tx("Milhares de programas a mais", "Thousands of programs more"), t.tx("Uma lista da comunidade diz onde cada programa deixa arquivos sobrando. Você escolhe quais limpar: nada dela vem marcado.", "A community list says where each program leaves files behind. You choose which to clean: nothing in it starts ticked."), |ui| {
                if busy {
                    ui::spinner(ui);
                } else if ui::go(ui, "Download", t.tx("Baixar a lista", "Download the list"), true).clicked() {
                    what = Some(engine::download_list);
                }
                if theirs && ui::act(ui, "Copy", t.tx("Copiar da outra edição", "Copy from the other edition"), !busy).clicked() {
                    what = Some(engine::copy_list);
                }
                ui::tip(ui, t.t("cleaner.defs.help"));
            });
            if let Some(f) = what {
                self.change(&ctx, t, f);
            }
            return;
        };
        let l: Vec<&Item> = self.items.iter().flatten().filter(|x| !x.own).collect();
        let looking = l.is_empty() && self.look.running();
        let mut line = format!("{} {}, {}. {} {}", t.tx("Lista", "List"), list.version, many(t, list.entries as u64, t.tx("{n} programa", "{n} program"), t.tx("{n} programas", "{n} programs")), t.t("cleaner.defs.date"), date(t, list.at));
        if self.refused > 0 {
            line += &format!(". {}", many(t, self.refused, t.tx("{n} regra recusada pela segurança", "{n} rule refused by the safety checks"), t.tx("{n} regras recusadas pela segurança", "{n} rules refused by the safety checks")));
        }
        let mut what = None::<fn(&Places, &I18n) -> _>;
        Banner { icon: "Package", tint: Some(P.violet), label: t.tx("Programas neste PC", "Programs on this PC").into(), big: if looking { t.tx("Procurando", "Looking").into() } else { t.num(l.len() as f64, 0) }, line, ..Default::default() }.show(ui, |ui| {
            if busy {
                ui::spinner(ui);
                return;
            }
            if ui::icon_button(ui, "Trash2", t.tx("Remover a lista", "Remove the list")).clicked() {
                what = Some(|at, _| engine::remove_list(at));
            }
            if ui::act(ui, "RefreshCw", t.tx("Atualizar", "Update"), true).on_hover_text(t.tx("Baixa a lista mais nova", "Downloads the newest list")).clicked() {
                what = Some(engine::download_list);
            }
            ui::tip(ui, t.t("cleaner.defs.help"));
        });
        if looking {
            ui.add_space(8.0);
            ui::waiting(ui, t, None, 6, 44.0);
            return;
        }
        ui.add_space(6.0);
        let (mut size, idle) = (false, !self.counting());
        ui.horizontal(|ui| {
            size = ui::at_right(ui, |ui| ui::act(ui, "Gauge", t.tx("Medir todos", "Measure all"), idle && l.iter().any(|x| !self.found.contains_key(&x.id))).on_hover_text(t.tx("Mostra quanto há em cada um, sem apagar nada", "Shows how much is in each one, and deletes nothing")).clicked());
            let wide = ui.available_width().min(360.0);
            ui::search(ui, &mut self.filter, t.t("cleaner.filter"), wide);
        });
        let want = dh_core::nav::plain(self.filter.trim());
        let mut groups: std::collections::BTreeMap<&str, Vec<&Item>> = Default::default();
        for x in l.iter().filter(|x| x.plain.contains(&want)) {
            groups.entry(group(t, &x.group)).or_default().push(x);
        }
        if groups.is_empty() {
            ui::empty(ui, "Search", t.tx("Nenhum programa com esse nome", "No program with that name"), "", |_| {});
        }
        let (mut click, mut whole) = (None, None);
        for (name, mut l) in groups {
            // the largest first, once all of them are known: an order that changes at each tick would move what is under the mouse
            if l.iter().all(|x| self.found.contains_key(&x.id)) {
                l.sort_by_key(|x| std::cmp::Reverse(self.found[&x.id].bytes));
            }
            if let Some(on) = self.heading(ui, t, name, &l) {
                whole = Some((l.iter().map(|x| (x.id.clone(), x.harmless())).collect::<Vec<_>>(), on));
            }
            ui::grid(ui, 420.0, l.len(), |ui, i| click = self.line(ui, t, l[i]).or(click.take()));
        }
        if size {
            self.queue.extend(l.iter().filter(|x| !self.found.contains_key(&x.id)).map(|x| x.id.clone()));
        }
        if let Some((ids, on)) = whole {
            self.all(ids, on);
        }
        self.click(click);
        if let Some(f) = what {
            self.change(&ctx, t, f);
        }
    }
    fn line(&self, ui: &mut Ui, t: &I18n, x: &Item) -> Option<Click> {
        let (name, found, on) = (x.name(t), self.found.get(&x.id), self.chosen.contains(&x.id));
        let size = found.map(|f| if f.files == 0 { t.tx("nada", "nothing").to_string() } else { t.bytes(f.bytes as f64) });
        let mut see = false;
        let r = ui::row(ui, &x.id, &name, on, 40.0, |ui| {
            ui::at_right(ui, |ui| {
                see = ui::icon_button(ui, "Eye", t.tx("Ver o que entra", "See what goes")).clicked();
                if self.coming(x) {
                    ui::spinner(ui);
                } else if let Some(s) = &size {
                    let some = found.is_some_and(|f| f.files > 0);
                    ui.label(RichText::new(s).font(theme::mono(12.0)).color(if some { P.strong } else { P.muted }));
                }
                if found.is_some_and(|f| !f.error.is_empty()) {
                    ui::badge(ui, t.tx("erro", "error"), P.warn).on_hover_text(&found.expect("just asked").error);
                }
                if x.personal(found) {
                    ui::badge(ui, t.tx("cookies ou histórico", "cookies or history"), P.warn);
                }
            });
            tick(ui, on);
            ui::lines(ui, &name, "");
        });
        r.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, format!("{name}. {}", size.as_deref().unwrap_or_default())));
        if see { Some(Click::Open(x.id.clone())) } else { r.clicked().then(|| Click::Tick(x.id.clone())) }
    }

    // ----------------------------------------------------------------- how files are deleted

    pub fn shredding(&mut self, ui: &mut Ui, cx: &Cx) {
        let t = cx.t;
        let ways = [
            (0, "Eraser", "Normal", t.tx("Rápido: só apaga", "Fast: just deletes")),
            (1, "Flame", t.t("cleaner.shred.1"), t.tx("Escreve por cima", "Writes over")),
            (3, "Flame", t.t("cleaner.shred.3"), t.tx("3 vezes mais lento", "3 times slower")),
            (7, "Flame", t.t("cleaner.shred.7"), t.tx("7 vezes mais lento", "7 times slower")),
        ];
        let now = ways.iter().find(|w| w.0 == self.shred).unwrap_or(&ways[0]);
        Banner { icon: if self.shred == 0 { "Eraser" } else { "Flame" }, label: t.t("cleaner.shred").into(), big: if self.shred == 0 { t.tx("Desligada", "Off") } else { now.2 }.into(), line: t.tx("Escreve por cima de cada arquivo antes de apagar, para que ninguém o recupere", "Writes over each file before deleting it, so that nobody can bring it back").into(), ..Default::default() }.show(ui, |_| {});
        ui.add_space(8.0);
        let min = if ui.available_width() > 960.0 { 230.0 } else { 280.0 };
        ui::grid(ui, min, ways.len(), |ui, i| {
            let (n, icon, name, line) = ways[i];
            if (Tick { icon, tint: P.teal, name, line, on: self.shred == n, one: true, ..Default::default() }).show(ui).0.clicked() {
                self.shred = n;
            }
        });
        ui.add_space(8.0);
        let drive = system().chars().next();
        let ssd = cx.sensors.shared.lock().unwrap_or_else(|e| e.into_inner()).0.drives.iter().any(|d| d.ssd == Some(true) && d.parts.iter().any(|p| p.letter == drive));
        if ssd {
            note(ui, "Info", P.muted, t.tx("O Windows deste PC está em um SSD. Nele isto quase não ajuda: o disco guarda cópias que ninguém alcança, e o TRIM já descarta o que foi apagado.", "Windows is on an SSD on this PC. There this hardly helps: the disk keeps copies that nobody can reach, and TRIM already discards what was deleted."));
        } else {
            note(ui, "Info", P.muted, t.t("cleaner.shredNote"));
        }
        note(ui, "Trash2", P.muted, t.tx("A Lixeira é sempre esvaziada do jeito normal.", "The Recycle Bin is always emptied the normal way."));
    }

    // ----------------------------------------------------------------- the questions of these parts

    pub fn ask_part(&mut self, ctx: &egui::Context, t: &I18n) {
        let Some(ask) = &self.ask else { return };
        let small = |ui: &mut Ui, s: &str| _ = ui.add(egui::Label::new(RichText::new(s).font(theme::mono(11.5)).color(P.muted)).wrap());
        let yes = match ask {
            Ask::Clean => return,
            Ask::Compact => {
                let l: Vec<_> = BROWSERS.iter().filter(|b| !self.off.contains(b.0) && self.dbs.iter().flatten().any(|d| d.browser == b.0 && d.state == Db::Ready)).map(|b| b.1).collect();
                question(ctx, t, "compact", t.tx("Compactar os dados?", "Compact the data?"), "", |ui| _ = ui.label(l.join(", ")), |ui| {
                    note(ui, "AppWindow", P.muted, t.tx("Feche estes navegadores antes. O que estiver aberto é pulado.", "Close these browsers first. What is open is skipped."));
                    note(ui, "ShieldCheck", P.muted, t.tx("Nenhum dado é apagado. Cada arquivo é verificado antes; se falhar, fica como está.", "No data is deleted. Each file is checked first; if that fails, it stays as it is."));
                }, |ui| ui::go(ui, "Archive", t.t("cleaner.vacuum"), true).clicked())
            }
            Ask::Registry => {
                let l: Vec<&Dead> = self.dead.iter().flatten().filter(|d| self.remove.contains(&d.id)).collect();
                question(ctx, t, "reg-clean", t.tx("Remover do registro?", "Remove from the registry?"), &many(t, l.len() as u64, t.tx("{n} entrada", "{n} entry"), t.tx("{n} entradas", "{n} entries")), |ui| {
                    for d in &l {
                        ui.label(RichText::new(&d.name).color(P.text));
                        small(ui, &format!("{}\n{} {}", d.key, t.tx("Não existe:", "Missing:"), d.missing));
                    }
                }, |ui| note(ui, "ShieldCheck", P.muted, t.t("cleaner.regConfirmWarn")), |ui| ui::risk(ui, "Trash2", t.t("cleaner.regConfirmAction"), true).clicked())
            }
            Ask::Restore(r) => question(ctx, t, "reg-restore", t.tx("Restaurar este backup?", "Restore this backup?"), &date(t, r.backup.at), |ui| r.lines.iter().for_each(|l| small(ui, l)), |ui| {
                note(ui, "Info", P.muted, t.tx("Isto volta para o registro como estava antes da limpeza.", "This goes back into the registry as it was before the cleaning."));
                if r.backup.old {
                    note(ui, "AlertTriangle", P.warn, t.tx("Este backup é de uma versão antiga, em uma pasta que outros programas podem mudar. Confira a lista antes.", "This backup is from an older version, in a folder that other programs can change. Check the list first."));
                }
            }, |ui| ui::go(ui, "Restore", t.t("cleaner.restore"), true).clicked()),
        };
        let Some(yes) = yes else { return };
        let ask = self.ask.take();
        if !yes {
            return;
        }
        match ask {
            Some(Ask::Compact) => self.look_at_browsers(ctx, true),
            Some(Ask::Registry) => {
                let (at, ids) = (self.at.clone(), self.remove.clone());
                let busy = proc::Busy::new("a limpeza do registro", "the registry cleanup");
                (self.error, self.said) = (None, None);
                self.reg.start(ctx, move || {
                    let _busy = busy;
                    engine::reg_clean(&at, &ids).map(|(gone, failed)| Reg::Removed(ids, gone, failed, Files::read(&at)))
                });
            }
            Some(Ask::Restore(r)) => {
                let at = self.at.clone();
                let busy = proc::Busy::new("a volta do registro", "putting the registry back");
                self.reg.start(ctx, move || {
                    let _busy = busy;
                    engine::restore(&at, &r).map(|()| Reg::Restored)
                });
            }
            _ => {}
        }
    }
}
