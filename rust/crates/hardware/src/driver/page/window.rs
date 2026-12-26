//! The windows over the page: every change is chosen and confirmed in one of them.
use super::*;
use crate::driver::areas::{self, Kind, kind};
use crate::driver::backup::{self, Pack};
use crate::driver::search::Wu;
use crate::driver::versions::{self as other, Fit, Others};
use dh_core::theme;
use dh_optimizer::wintools::{Finding, diagnose_update};
use eframe::egui::{Align, FontId, Layout, Rect, RichText, ScrollArea, Sense, pos2, vec2};

pub(super) enum Window {
    /// How to install these.
    Install(Vec<Item>),
    /// The drivers Windows already has for this device: the question, the answer and the one that was chosen.
    Versions(Device, Job<Result<Others, String>>, Option<Result<Others, String>>, Option<Fit>),
    /// NVIDIA's package of an older version.
    Back(String, Device),
    Forget(String),
    /// What to copy, and the folder that is being chosen.
    Save(Vec<(Pack, bool)>, ui::Ask<PathBuf>),
    Restore(Vec<(Pack, bool)>),
    /// What keeps Windows Update from working.
    Diagnosis(Job<Result<Vec<Finding>, String>>, Option<Result<Vec<Finding>, String>>),
    /// Windows Update from the start.
    Zero,
}
impl Window {
    pub fn versions(d: Device) -> Self {
        Self::Versions(d, Default::default(), None, None)
    }
}

/// The body of every window: its name, a way out and what is in it. True: closed.
fn frame(ctx: &egui::Context, t: &I18n, id: &str, wide: f32, title: &str, add: impl FnOnce(&mut Ui)) -> bool {
    let wide = wide.min(ctx.content_rect().width() - 80.0);
    let m = ui::modal(ctx, egui::Id::unique(id)).show(ctx, |ui| {
        ui.set_width(wide);
        let x = ui.horizontal(|ui| {
            let x = ui::at_right(ui, |ui| ui::icon_button(ui, "X", t.tx("Fechar", "Close")).clicked());
            ui.add(egui::Label::new(RichText::new(title).font(theme::semibold(17.0)).color(P.strong)).truncate());
            x
        }).inner;
        ui.add_space(6.0);
        add(ui);
        x
    });
    m.inner || m.should_close()
}
/// The buttons at the bottom, from the far right on. In a line as tall as they are: in the middle of all the room that is
/// left, they would keep a window from getting smaller with what is in it.
fn last(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> (bool, bool)) -> (bool, bool) {
    ui.add_space(10.0);
    let line = vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(line, Layout::right_to_left(Align::Center), add).inner
}
/// The one that does it and the way out: which one was pressed.
fn end(ui: &mut Ui, t: &I18n, icon: &'static str, text: &str, on: bool) -> (bool, bool) {
    last(ui, |ui| (ui::go(ui, icon, text, on).clicked(), ui::button(ui, t.tx("Cancelar", "Cancel"), true).clicked()))
}
/// What Windows said, when it said something.
fn detail(e: &str) -> &str {
    if e == "--" { "" } else { e }
}
fn note(ui: &mut Ui, icon: &'static str, text: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 9.0;
        ui::icon(ui, icon, 16.0, P.muted);
        ui.add(egui::Label::new(RichText::new(text).size(12.5).color(P.muted)).wrap());
    });
}
/// One of a few ways, with what it means. The whole of it is the button.
fn way(ui: &mut Ui, icon: &'static str, name: &str, line: &str, on: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 66.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
    let tint = ui::here(ui.ctx()).tint;
    let hot = ui::surface(ui, r, &resp, tint, on);
    ui::glyph_at(ui, icon, tint, Rect::from_center_size(pos2(r.left() + 34.0, r.center().y), vec2(38.0, 38.0)), hot);
    let wide = r.width() - 78.0;
    let (a, b) = (ui::text_in(ui, name, theme::medium(13.5), P.strong, wide, 1), ui::text_in(ui, line, FontId::proportional(12.0), P.muted, wide, 2));
    let y = r.center().y - (a.size().y + b.size().y + 2.0) / 2.0;
    let h = a.size().y;
    ui.painter().galley(pos2(r.left() + 64.0, y), a, P.strong);
    ui.painter().galley(pos2(r.left() + 64.0, y + h + 2.0), b, P.muted);
    resp.clicked()
}

impl Page {
    pub(super) fn windows(&mut self, ctx: &egui::Context, t: &I18n) -> Option<Act> {
        let mut w = self.window.take()?;
        let (mut todo, mut no) = (None, false);
        let close = match &mut w {
            Window::Install(l) => self.install_window(ctx, t, l, &mut todo),
            Window::Versions(d, ask, l, pick) => versions_window(ctx, t, d, ask, l, pick, &mut todo),
            Window::Back(v, d) => frame(ctx, t, "driver back", 480.0, &t.tx("Voltar para a {v}", "Go back to {v}").replace("{v}", v), |ui| {
                ui.label(RichText::new(t.tx("O instalador da NVIDIA abre com esta versão, e você termina nele.", "NVIDIA's installer opens with this version, and you finish there.")).color(P.text));
                ui.add_space(4.0);
                note(ui, "Archive", t.tx("O pacote já está neste PC: não precisa de internet.", "The package is already on this PC: no internet needed."));
                let (yes, n) = end(ui, t, "AppWindow", t.tx("Abrir o instalador", "Open the installer"), true);
                no = n;
                if yes {
                    let (v, from, name) = (v.clone(), d.shown(), d.name.clone());
                    todo = Some(Act::Change(Busy::new("a volta a um driver anterior", "going back to an earlier driver"), Box::new(move || backup::go_back(&v, &from, &name).map(|()| Did::GoingBack(v)))));
                }
            }),
            Window::Forget(v) => frame(ctx, t, "driver forget", 440.0, &t.tx("Apagar o pacote {v}?", "Delete the package {v}?").replace("{v}", v), |ui| {
                ui.label(RichText::new(t.tx("O driver em uso não muda. Você só perde a volta para esta versão sem internet.", "The driver in use does not change. You only lose the way back to this version without the internet.")).color(P.text));
                let (yes, n) = last(ui, |ui| (ui::risk(ui, "Trash2", t.tx("Apagar", "Delete"), true).clicked(), ui::button(ui, t.tx("Cancelar", "Cancel"), true).clicked()));
                no = n;
                if yes {
                    let v = v.clone();
                    todo = Some(Act::Change(Busy::new("apagar um pacote de driver", "deleting a driver package"), Box::new(move || backup::forget(&v).map(|()| Did::Forgotten))));
                }
            }),
            Window::Save(l, to) => {
                if let Some(dir) = to.poll() {
                    let l: Vec<Pack> = l.iter().filter(|p| p.1).map(|p| p.0.clone()).collect();
                    let (at, stop) = self.counted(l.len());
                    todo = Some(Act::Change(Busy::new("a cópia dos drivers", "copying the drivers"), Box::new(move || backup::export(&l, &dir, &stop, backup::copy_out, |n| at.store(n, Relaxed)).map(|(d, bad)| Did::Exported(d, bad)))));
                }
                packs_window(ctx, t, "driver save", t.tx("Salvar os drivers", "Save the drivers"), l, |ui, n, size| {
                    note(ui, "Info", t.tx("Cada driver vai para uma pasta, pronto para ser colocado de volta neste PC ou depois de formatar.", "Each driver goes to a folder, ready to be put back on this PC or after a reinstall."));
                    let (yes, no) = end(ui, t, "FolderOpen", &if n == 0 { t.tx("Escolher a pasta", "Choose the folder").to_string() } else { format!("{} ({size})", t.tx("Escolher a pasta", "Choose the folder")) }, n > 0 && !to.running());
                    if yes {
                        to.open(ui.ctx(), |d| d.pick_folder());
                    }
                    no
                })
            }
            Window::Restore(l) => {
                let list: Vec<Pack> = l.iter().filter(|p| p.1).map(|p| p.0.clone()).collect();
                packs_window(ctx, t, "driver restore", t.tx("Colocar drivers de volta", "Put drivers back"), l, |ui, n, _| {
                    note(ui, "ShieldCheck", t.tx("Só entra o que tem assinatura digital válida. O Windows usa cada driver só se ele for melhor que o atual.", "Only what has a valid digital signature goes in. Windows uses each driver only when it is better than the current one."));
                    let (yes, no) = end(ui, t, "Undo2", &t.tx("Colocar de volta ({n})", "Put back ({n})").replace("{n}", &n.to_string()), n > 0);
                    if yes {
                        let (at, stop) = self.counted(list.len());
                        todo = Some(Act::Change(Busy::new("a volta dos drivers salvos", "putting saved drivers back"), Box::new(move || backup::restore(&list, &stop, |n| at.store(n, Relaxed)).map(Did::Restored))));
                    }
                    no
                })
            }
            Window::Diagnosis(ask, l) => diagnosis_window(ctx, t, ask, l, &mut todo),
            Window::Zero => frame(ctx, t, "driver wu zero", 500.0, &format!("{}?", t.t("wudiag.fix")), |ui| {
                for (icon, text) in [
                    ("Power", t.tx("Os serviços do Windows Update são ligados, também os que alguém desligou de propósito. O DarkHub anota quais eram e pode desligá-los de novo.", "The services of Windows Update are switched on, also the ones that somebody turned off on purpose. DarkHub writes down which ones and can turn them off again.")),
                    ("RefreshCw", t.tx("As pastas de download recomeçam vazias. A lista de atualizações feitas some das Configurações do Windows, mas nada é desinstalado.", "The download folders start empty. The list of past updates disappears from Windows Settings, but nothing is uninstalled.")),
                ] {
                    note(ui, icon, text);
                    ui.add_space(4.0);
                }
                let (yes, n) = end(ui, t, "Wrench", t.t("wudiag.fix"), true);
                no = n;
                if yes {
                    todo = Some(Act::Change(Busy::new("o reparo do Windows Update", "the Windows Update repair"), Box::new(|| repair::from_zero().map(|()| Did::UpdateFromZero))));
                }
            }),
        };
        if !close && !no && todo.is_none() {
            self.window = Some(w);
        }
        todo
    }

    /// For work that goes one by one: where it says how far it is, and hears that it must stop.
    fn counted(&mut self, all: usize) -> (Arc<AtomicUsize>, Arc<AtomicBool>) {
        (self.steps, self.cancel) = ((Default::default(), all), Default::default());
        (self.steps.0.clone(), self.cancel.clone())
    }

    fn install_window(&mut self, ctx: &egui::Context, t: &I18n, l: &[Item], todo: &mut Option<Act>) -> bool {
        let maker = |v: Vendor| l.iter().any(|i| i.source == Source::Maker(v));
        let again = l.iter().all(|i| !i.installed.is_empty() && i.installed == i.version);
        let title = match l.len() {
            1 if again => t.tx("Reinstalar o driver", "Reinstall the driver").to_string(),
            1 => t.tx("Instalar o driver", "Install the driver").to_string(),
            n => t.tx("Instalar {n} drivers", "Install {n} drivers").replace("{n}", &n.to_string()),
        };
        let mut no = false;
        frame(ctx, t, "driver install", 580.0, &title, |ui| {
            let tint = ui::here(ui.ctx()).tint;
            // the ways below must fit in a small window too
            ScrollArea::vertical().max_height((ui.ctx().content_rect().height() - 560.0).clamp(50.0, 196.0)).show(ui, |ui| for i in l {
                let size = if i.size > 0 { t.bytes(i.size as f64) } else { String::new() };
                let d = self.s.devices.iter().find(|d| i.on.contains(&d.id));
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 46.0), Layout::left_to_right(Align::Center), |ui| {
                    ui::glyph(ui, d.map_or("Puzzle", areas::picture), tint, 36.0);
                    ui.add_space(4.0);
                    ui::lines(ui, if i.device.is_empty() { &i.title } else { &i.device }, &line([brings(i).as_str(), source(t, i.source), &size]));
                });
            });
            ui.add_space(8.0);
            let nvidia = maker(Vendor::Nvidia);
            if nvidia || maker(Vendor::Intel) {
                let v = if nvidia { "NVIDIA" } else { "Intel" };
                if l.len() > 1 {
                    ui.label(RichText::new(t.tx("Como instalar o da {v}", "How to install {v}'s").replace("{v}", v)).size(12.5).color(P.muted));
                }
                let mut ways = vec![
                    (How::Express, "Zap", t.tx("Rápida", "Express"), t.tx("Mantém as suas configurações", "Keeps your settings").to_string()),
                    (How::Clean, "Eraser", t.tx("Limpa", "Clean"), t.tx("Volta tudo ao padrão de fábrica", "Everything back to the factory settings").to_string()),
                ];
                if nvidia {
                    ways.push((How::DriverOnly, "Chip", t.tx("Só o driver", "Only the driver"), t.tx("Sem o aplicativo da NVIDIA", "Without NVIDIA's app").to_string()));
                }
                ways.push((How::Window, "AppWindow", t.tx("Eu escolho", "I choose"), t.tx("Abre o instalador da {v}", "Opens {v}'s installer").replace("{v}", v)));
                ui::grid(ui, 220.0, ways.len(), |ui, n| {
                    let (how, icon, name, line) = &ways[n];
                    if way(ui, icon, name, line, self.how == *how) {
                        self.how = *how;
                    }
                });
                ui.add_space(10.0);
            }
            if maker(Vendor::Amd) {
                note(ui, "AppWindow", t.tx("O instalador da AMD abre a própria janela, e você termina nele.", "AMD's installer opens its own window, and you finish there."));
                ui.add_space(6.0);
            }
            let mut on = self.choices.restore;
            ui::setting(ui, "LifeBuoy", t.tx("Criar um ponto de restauração antes", "Make a restore point first"), t.tx("Para desfazer tudo se algo der errado. Se a Proteção do Sistema estiver desligada, ela é ligada e continua ligada.", "To undo everything if something goes wrong. If System Protection is off, it is turned on and stays on."), |ui| ui::switch(ui, &mut on, t.tx("Criar um ponto de restauração antes", "Make a restore point first")));
            if on != self.choices.restore {
                self.choices.restore = on;
                self.choices.save();
            }
            ui.add_space(8.0);
            let mut text = t.tx("Só entram pacotes com assinatura digital da Microsoft ou do próprio fabricante. A tela pode piscar ou ficar preta por alguns segundos.", "Only packages signed by Microsoft or by the maker itself are used. The screen may flicker or go black for a few seconds.").to_string();
            if l.iter().any(|i| i.source == Source::Update) && (self.unlocked || matches!(self.s.wu, Some(Wu::Blocked(_)))) {
                text = format!("{text} {}", t.t("drvx.confirm.wu"));
            }
            note(ui, "ShieldCheck", &text);
            let (yes, n) = end(ui, t, "Download", t.tx("Instalar agora", "Install now"), !self.busy());
            no = n;
            if yes {
                *todo = Some(Act::Install(l.to_vec()));
            }
        }) || no
    }
}

fn versions_window(ctx: &egui::Context, t: &I18n, d: &Device, ask: &mut Job<Result<Others, String>>, l: &mut Option<Result<Others, String>>, pick: &mut Option<Fit>, todo: &mut Option<Act>) -> bool {
    if let Some(r) = ask.poll() {
        *l = Some(r.unwrap_or(Err("--".into())));
    }
    if l.is_none() && !ask.running() {
        let d = d.clone();
        ask.start(ctx, move || other::others(&d));
    }
    let mut no = false;
    frame(ctx, t, "driver versions", 560.0, t.tx("Outras versões neste PC", "Other versions on this PC"), |ui| {
        ui.label(RichText::new(line([d.name.as_str(), &format!("{} {}", t.tx("em uso:", "in use:"), d.shown())])).color(P.muted));
        ui.add_space(8.0);
        let mut row = |ui: &mut Ui, f: &Fit, line: &str| {
            let on = pick.as_ref() == Some(f);
            if way(ui, if on { "CheckCircle2" } else { "Layers" }, &format!("{} · {}", f.name, f.shown(d)), line, on) {
                *pick = Some(f.clone());
            }
        };
        match l {
            None => for _ in 0..2 {
                ui::skeleton(ui, vec2(ui.available_width(), 66.0));
            },
            Some(Err(e)) => ui::notice(ui, P.bad, &line([t.tx("O Windows não respondeu", "Windows did not answer"), detail(e)])),
            Some(Ok(o)) if o.makers.is_empty() && o.generic.is_none() => note(ui, "Info", t.tx("O Windows não guarda outro driver para este dispositivo.", "Windows keeps no other driver for this device.")),
            Some(Ok(o)) => {
                ScrollArea::vertical().max_height(300.0).show(ui, |ui| for f in &o.makers {
                    row(ui, f, &line([f.provider.as_str(), &date(t, &f.date), &f.file()]));
                });
                if o.makers.is_empty() {
                    note(ui, "Info", t.tx("Não há outra versão do fabricante guardada.", "No other version of the maker is kept."));
                    ui.add_space(4.0);
                }
                if let Some(f) = &o.generic {
                    ui.add_space(6.0);
                    ui::section(ui, t.tx("Genérico da Microsoft", "Microsoft's generic one"));
                    row(ui, f, if d.display { t.tx("Só o básico: jogos ficam lentos e a tela pode mudar de resolução. Serve para um teste.", "Only the basics: games get slow and the resolution may change. Good for a test.") } else { t.tx("Só o básico: algumas funções do aparelho podem sumir. Serve para um teste.", "Only the basics: some functions of the device may disappear. Good for a test.") });
                }
            }
        }
        let (yes, n) = end(ui, t, "Layers", t.tx("Trocar o driver", "Change the driver"), pick.is_some());
        no = n;
        if yes && let Some(f) = pick.clone() {
            let d = d.clone();
            *todo = Some(Act::Change(Busy::new("a troca de um driver", "changing a driver"), Box::new(move || other::change(&d, &f).map(Did::Changed))));
        }
    }) || no
}

fn part_of(p: &Pack) -> Option<Kind> {
    kind(&Device { id: "PCI".into(), class: p.class.clone(), display: p.class.eq_ignore_ascii_case("Display"), ..Default::default() })
}
/// Drivers to choose, with their sizes. `foot` gets how many are chosen and how big they are, and says whether to close.
fn packs_window(ctx: &egui::Context, t: &I18n, id: &str, title: &str, l: &mut [(Pack, bool)], foot: impl FnOnce(&mut Ui, usize, &str) -> bool) -> bool {
    let mut no = false;
    frame(ctx, t, id, 600.0, title, |ui| {
        let all = l.iter().all(|p| p.1);
        let n = l.iter().filter(|p| p.1).count();
        ui.horizontal(|ui| {
            ui.label(RichText::new(t.tx("{n} de {all} escolhidos", "{n} of {all} chosen").replace("{n}", &n.to_string()).replace("{all}", &l.len().to_string())).color(P.muted));
            if ui::small(ui, if all { t.tx("Nenhum", "None") } else { t.tx("Todos", "All") }).clicked() {
                l.iter_mut().for_each(|p| p.1 = !all);
            }
        });
        ui.add_space(4.0);
        ScrollArea::vertical().max_height((ctx.content_rect().height() - 330.0).clamp(160.0, 400.0)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            for (p, on) in l.iter_mut() {
                let k = part_of(p);
                let name = format!("{} · {}", if p.provider.is_empty() { &p.inf } else { &p.provider }, k.map_or(t.tx("Complemento", "Add-on"), |k| k.name(t)));
                let r = ui::row(ui, &p.file, &name, *on, 48.0, |ui| {
                    ui::at_right(ui, |ui| {
                        ui.label(RichText::new(t.bytes(p.size as f64)).size(12.5).color(P.soft));
                        if p.microsoft == Some(false) {
                            ui::badge(ui, t.tx("Sem assinatura da Microsoft", "Not signed by Microsoft"), P.warn).on_hover_text(t.tx("Foi assinado só pelo fabricante. Se o Windows recusar de volta, é por isso.", "It was signed only by its maker. If Windows refuses it later, that is why."));
                        }
                    });
                    let c = ui.add(ui::Check::new(on, ""));
                    c.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, true, &name));
                    ui.add_space(4.0);
                    ui::icon(ui, k.map_or("Puzzle", Kind::icon), 18.0, P.soft);
                    ui.add_space(4.0);
                    ui::lines(ui, &name, &line([p.version.as_str(), &date(t, &p.date), &p.inf]));
                });
                if r.clicked() {
                    *on = !*on;
                }
            }
        });
        ui.add_space(6.0);
        let size = l.iter().filter(|p| p.1).map(|p| p.0.size).sum::<u64>();
        no = foot(ui, n, &t.bytes(size as f64));
    }) || no
}

fn diagnosis_window(ctx: &egui::Context, t: &I18n, ask: &mut Job<Result<Vec<Finding>, String>>, l: &mut Option<Result<Vec<Finding>, String>>, todo: &mut Option<Act>) -> bool {
    if let Some(r) = ask.poll() {
        *l = Some(r.unwrap_or(Err("--".into())));
    }
    if l.is_none() && !ask.running() {
        ask.start(ctx, diagnose_update);
    }
    let mut no = false;
    frame(ctx, t, "driver wu", 580.0, t.t("wudiag.title"), |ui| {
        let fill = |k: String, f: &Finding| f.data.iter().fold(t.t(&k).to_string(), |s, (k, v)| s.replace(&format!("{{{k}}}"), v));
        match l {
            None => {
                ui.horizontal(|ui| {
                    ui::spinner(ui);
                    ui.label(RichText::new(t.tx("Conferindo serviços, políticas, DNS, conexão, relógio, espaço e firewall. Nada muda no PC.", "Checking services, policies, DNS, connection, clock, space and firewall. Nothing changes on the PC.")).color(P.muted));
                });
                ui::skeleton(ui, vec2(ui.available_width(), 120.0));
            }
            Some(Err(e)) => ui::notice(ui, P.bad, &line([t.t("wudiag.fail"), detail(e)])),
            Some(Ok(l)) if l.is_empty() => ui::notice(ui, P.ok, t.t("wudiag.clean")),
            Some(Ok(l)) => {
                ScrollArea::vertical().max_height(320.0).show(ui, |ui| for f in l.iter() {
                    ui.horizontal(|ui| {
                        ui::icon(ui, "AlertTriangle", 18.0, if f.bad { P.bad } else { P.warn });
                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.add(egui::Label::new(RichText::new(fill(format!("wudiag.{}", f.id), f)).color(P.text)).wrap());
                            ui.add(egui::Label::new(RichText::new(fill(format!("wudiag.{}.fix", f.id), f)).size(12.5).color(P.muted)).wrap());
                        });
                    });
                    ui.add_space(6.0);
                });
            }
        }
        ui.add_space(8.0);
        note(ui, "Info", t.tx("Reiniciar o Windows Update esvazia os downloads e liga o que estiver desligado nele.", "Restarting Windows Update empties its downloads and switches on what is turned off in it."));
        // with nothing wrong, the way out comes first
        let (yes, n) = if matches!(l, Some(Ok(l)) if l.is_empty()) {
            last(ui, |ui| {
                let n = ui::button(ui, t.tx("Fechar", "Close"), true).clicked();
                (ui::act(ui, "Wrench", t.t("wudiag.fix"), true).clicked(), n)
            })
        } else {
            end(ui, t, "Wrench", t.t("wudiag.fix"), l.is_some())
        };
        no = n;
        if yes {
            *todo = Some(Act::Open(Window::Zero));
        }
    }) || no
}
