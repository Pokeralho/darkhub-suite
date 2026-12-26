//! "Backup and history": copies of the drivers, ways back, and what DarkHub changed.
use super::*;
use crate::driver::backup::{self, Pack};
use crate::driver::store;
use crate::driver::versions as other;
use dh_core::sys;
use eframe::egui::{RichText, Sense, vec2};

#[derive(Default)]
pub(super) struct Saved {
    /// NVIDIA's packages that are here: version and size.
    pub kept: Vec<(String, u64)>,
    /// Something changed since it was read.
    pub stale: bool,
    pub journal: Vec<Entry>,
    began: bool,
    read: Job<(Vec<(String, u64)>, Vec<Entry>)>,
    /// The makers' drivers in Windows, once this part was opened.
    pub packs: Option<Vec<Pack>>,
    look: Stream<Vec<Pack>>,
    folder: ui::Ask<PathBuf>,
    inside: Job<Vec<Pack>>,
    /// The folder that was chosen has no driver in it.
    empty: bool,
}

impl Saved {
    #[cfg(test)]
    pub fn with(kept: Vec<(String, u64)>, journal: Vec<Entry>) -> Self {
        Self { began: true, kept, journal, ..Default::default() }
    }
    /// `Meu PC` also offers the way back.
    pub fn hear(&mut self, ctx: &egui::Context) {
        if (!std::mem::replace(&mut self.began, true) || self.stale) && !self.read.running() {
            self.stale = false;
            self.packs = None;
            self.read.start(ctx, || (backup::kept(), store::journal()));
        }
        if let Some(Ok(r)) = self.read.poll() {
            (self.kept, self.journal) = r;
        }
        if let Some(l) = self.look.poll().pop() {
            self.packs = Some(l);
        }
    }
    /// The graphics driver is most of the size, and its maker always has it: it stays out until it is asked for.
    pub fn window(&self) -> Option<Window> {
        let l = self.packs.as_ref()?;
        Some(Window::Save(l.iter().map(|p| (p.clone(), !p.class.eq_ignore_ascii_case("Display"))).collect(), Default::default()))
    }
}

impl Page {
    pub(super) fn saved(&mut self, ui: &mut Ui, t: &I18n) -> Option<Act> {
        self.said(ui, t, Tab::Saved);
        let ctx = ui.ctx().clone();
        let free = !self.busy();
        let mut todo = None;
        let s = &mut self.saved;
        if s.packs.is_none() && !s.look.running() && !s.look.died() && free {
            s.look.start(&ctx, |out| {
                let mut l = backup::packs();
                out.send(l.clone());
                backup::check(&mut l);
                out.send(l);
            });
        }
        if let Some(d) = s.folder.poll() {
            s.empty = false;
            s.inside.start(&ctx, move || backup::inside(&d));
        }
        if let Some(r) = s.inside.poll() {
            let l = r.unwrap_or_default();
            s.empty = l.is_empty();
            if !l.is_empty() {
                todo = Some(Act::Open(Window::Restore(l.into_iter().map(|p| (p, true)).collect())));
            }
        }
        if s.empty {
            ui::notice(ui, P.warn, t.tx("Nenhum driver salvo foi encontrado aqui. Escolha a pasta que o DarkHub criou, com o nome Drivers e a data.", "No saved driver was found here. Choose the folder that DarkHub made, named Drivers and the date."));
            ui.add_space(6.0);
        }
        if self.work.running() && self.steps.1 > 0 {
            self.copying(ui, t);
        }

        let tint = ui::here(&ctx).tint;
        let s = &mut self.saved;
        let reading = if s.look.died() {
            t.tx("Não deu para ler os drivers deste PC", "The drivers of this PC could not be read")
        } else if s.look.running() {
            t.tx("Lendo os drivers deste PC", "Reading the drivers of this PC")
        } else {
            // it waits for what is running now
            t.tx("Uma cópia para usar depois de formatar", "A copy to use after a clean install")
        };
        let all = s.packs.as_ref().map_or(reading.to_string(), |l| format!("{}, {}", count(l.len(), t.tx("1 driver de fabricante", "1 driver from a maker"), t.tx("drivers de fabricantes", "drivers from makers")), t.bytes(l.iter().map(|p| p.size).sum::<u64>() as f64)));
        let point = self.s.restore.map_or(t.tx("Volta o Windows inteiro a um ponto anterior", "Takes Windows back to an earlier point").to_string(), |p| t.tx("Último ponto criado pelo DarkHub: {d}", "Last point made by DarkHub: {d}").replace("{d}", &when(t, p.at)));
        let back = if s.inside.running() { t.tx("Lendo a pasta", "Reading the folder") } else { t.tx("De uma pasta salva antes, sem internet", "From a saved folder, no internet needed") };
        ui::grid(ui, 280.0, 3, |ui, n| {
            let (icon, name, line, on) = [
                ("Save", t.tx("Salvar os drivers deste PC", "Save the drivers of this PC"), all.as_str(), free && s.packs.is_some()),
                ("Undo2", t.tx("Colocar drivers de volta", "Put drivers back"), back, free && !s.inside.running()),
                ("LifeBuoy", t.tx("Restauração do Sistema", "System Restore"), point.as_str(), true),
            ][n];
            if ui.add_enabled_ui(on, |ui| ui::tile(ui, icon, tint, name, line, None)).inner.clicked() {
                match n {
                    0 => todo = s.window().map(Act::Open),
                    1 => s.folder.open(&ctx, |d| d.pick_folder()),
                    _ => {
                        sys::open_path(&crate::driver::system32("rstrui.exe"));
                    }
                }
            }
        });
        ui.add_space(14.0);

        if self.s.devices.iter().any(|d| d.gpu == Some(Vendor::Nvidia)) || !self.saved.kept.is_empty() {
            self.kept(ui, t, free, &mut todo);
            ui.add_space(14.0);
        }
        self.journal(ui, t, &mut todo);
        todo
    }

    fn copying(&mut self, ui: &mut Ui, t: &I18n) {
        let (at, all) = (self.steps.0.load(Relaxed), self.steps.1);
        ui::card(ui, |ui| ui.horizontal(|ui| {
            ui::at_right(ui, |ui| if ui::act(ui, "X", t.tx("Cancelar", "Cancel"), !self.cancel.load(Relaxed)).clicked() {
                self.cancel.store(true, Relaxed);
            });
            ui::spinner(ui);
            // the driver being copied is finished first
            let text = if self.cancel.load(Relaxed) { t.tx("Cancelando", "Cancelling").into() } else { t.tx("Driver {n} de {all}", "Driver {n} of {all}").replace("{n}", &(at + 1).min(all).to_string()).replace("{all}", &all.to_string()) };
            ui.label(RichText::new(text).color(P.text));
            let wide = ui.available_width().min(420.0);
            ui::bar(ui, at as f32 / all as f32, P.corona, wide);
        }));
        ui.ctx().request_repaint_after(Duration::from_millis(200));
        ui.add_space(8.0);
    }

    /// The way back without the internet.
    fn kept(&self, ui: &mut Ui, t: &I18n, free: bool, todo: &mut Option<Act>) {
        let card = self.s.devices.iter().find(|d| d.gpu == Some(Vendor::Nvidia));
        ui::section(ui, t.tx("Drivers da NVIDIA guardados", "NVIDIA drivers kept here"));
        ui.add_space(4.0);
        ui::card(ui, |ui| {
            if self.saved.kept.is_empty() {
                ui.horizontal(|ui| {
                    ui::icon(ui, "Archive", 18.0, P.muted);
                    ui.label(RichText::new(t.tx("O próximo driver da NVIDIA que o DarkHub instalar fica guardado aqui, para voltar a ele sem internet.", "The next NVIDIA driver that DarkHub installs is kept here, for a way back without the internet.")).size(13.0).color(P.muted));
                });
            }
            for (v, size) in &self.saved.kept {
                let used = card.is_some_and(|d| d.shown() == *v);
                line_of(ui, "Gpu", &format!("NVIDIA {v}"), &line([t.bytes(*size as f64).as_str(), if used { t.tx("em uso", "in use") } else { "" }]), P.muted, |ui| {
                    if ui.add_enabled_ui(free, |ui| ui::icon_button(ui, "Trash2", &t.tx("Apagar o pacote {v}", "Delete the package {v}").replace("{v}", v))).inner.clicked() {
                        *todo = Some(Act::Open(Window::Forget(v.clone())));
                    }
                    if let Some(d) = card.filter(|_| !used) && ui::act(ui, "Undo2", t.tx("Voltar para esta", "Go back to this one"), free).clicked() {
                        *todo = Some(Act::Open(Window::Back(v.clone(), d.clone())));
                    }
                });
            }
        });
    }

    fn journal(&self, ui: &mut Ui, t: &I18n, todo: &mut Option<Act>) {
        ui::section(ui, t.tx("O que o DarkHub mudou", "What DarkHub changed"));
        ui.add_space(4.0);
        ui::card(ui, |ui| {
            if self.saved.journal.is_empty() {
                ui.horizontal(|ui| {
                    ui::icon(ui, "History", 18.0, P.muted);
                    ui.label(RichText::new(t.tx("Nada ainda. Cada driver instalado aparece aqui, com a versão de antes e a de depois.", "Nothing yet. Every installed driver shows up here, with the version before and after.")).size(13.0).color(P.muted));
                });
            }
            let short = ui.scope_id().with("short");
            let all = ui.data(|d| d.get_temp::<bool>(short)).unwrap_or(false);
            let shown = if all { usize::MAX } else { 8 };
            let start = started();
            for e in self.saved.journal.iter().take(shown) {
                let (text, icon, c) = how_it_went(t, e, start);
                line_of(ui, icon, &e.device, &line([versions(&e.from, &e.to).as_str(), &text]), c, |ui| {
                    // the newest one of a device: its other versions are one click away
                    let first = self.saved.journal.iter().find(|x| x.device == e.device).is_some_and(|x| std::ptr::eq(x, e));
                    if let Some(d) = self.s.devices.iter().find(|d| first && d.name == e.device && other::can_choose(d)) && ui::act(ui, "Layers", t.tx("Outras versões", "Other versions"), !self.busy()).clicked() {
                        *todo = Some(Act::Open(Window::versions(d.clone())));
                    }
                    ui.label(RichText::new(when(t, e.at)).size(12.0).color(P.muted));
                });
            }
            if self.saved.journal.len() > shown && ui::more(ui, &t.tx("Mostrar os {n}", "Show all {n}").replace("{n}", &self.saved.journal.len().to_string())).clicked() {
                ui.data_mut(|d| d.insert_temp(short, true));
            }
        });
    }
}

/// When Windows started, Unix ms. Turning a PC off and on may only wake it up, and that does not count: a driver that waits
/// for a restart waits for a real one.
fn started() -> i64 {
    chrono::Utc::now().timestamp_millis() - unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } as i64
}
/// How a change of the journal went, as it is now: words, icon and colour. `start`: of Windows.
pub(super) fn how_it_went(t: &I18n, e: &Entry, start: i64) -> (String, &'static str, Color32) {
    let (text, c) = status(t, if e.result == Status::Reboot && e.at < start { Status::Done } else { e.result });
    match e.result {
        Status::Failed => (line([text.as_str(), &why(t, &e.detail)]), "AlertTriangle", c),
        // DarkHub does not know how the person went on
        Status::Opened => (t.tx("o instalador foi aberto", "its installer was opened").into(), "AppWindow", P.muted),
        Status::Reboot if e.at >= start => (text, "Clock", c),
        Status::Done | Status::Reboot => (text, "CheckCircle2", c),
        _ => (text, "Info", c),
    }
}

/// A line that is only read: the icon has the colour of the state.
fn line_of(ui: &mut Ui, icon: &'static str, name: &str, text: &str, color: Color32, right: impl FnOnce(&mut Ui)) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::left_to_right(egui::Align::Center)));
    ui::at_right(&mut ui, right);
    ui.add_space(4.0);
    ui::icon(&mut ui, icon, 20.0, color);
    ui.add_space(8.0);
    ui::lines(&mut ui, name, text);
}
