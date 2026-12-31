//! "Updates": what is newer and who says so, and how the installation is going.
use super::*;
use crate::driver::areas::{self, kind};
use crate::driver::search::Wu;
use dh_core::{motion, sys, theme};
use eframe::egui::{Align, FontId, Layout, RichText, Sense, vec2};

/// The package of Intel, which the person downloads.
#[derive(Default)]
pub(super) struct Updates {
    /// And its size.
    file: ui::Ask<(PathBuf, u64)>,
    wrong: bool,
}

/// What one source said.
#[derive(Debug, PartialEq)]
pub(super) enum Answer {
    Waiting(String),
    New(usize),
    Nothing,
    Off,
    Silent,
    /// The search ended before it said anything.
    Stopped,
    /// Only a person gets it, in the browser.
    Browser,
}
impl Answer {
    pub fn heard(&self) -> bool {
        matches!(self, Answer::New(_) | Answer::Nothing)
    }
}

/// A PC whose network has no driver cannot download the one it needs; Windows brings the driver for this.
pub fn by_phone(t: &I18n) -> &str {
    t.tx("Se falta o driver da rede, ligue um celular Android por cabo USB e ative nele a opção Ancoragem USB (ou Tethering USB): o PC usa a internet dele.", "If the network driver is what is missing, connect an Android phone by USB cable and turn on USB tethering on it: the PC uses its internet.")
}

impl Page {
    pub(super) fn updates(&mut self, ui: &mut Ui, t: &I18n) -> Option<Act> {
        if self.installing || self.outcome.is_some() {
            return self.progress(ui, t);
        }
        self.said(ui, t, Tab::Updates);
        if self.left_on && !self.look.running() && !self.busy() {
            ui::notice(ui, P.warn, t.tx("O Windows Update ficou ligado desde a última busca, porque não deu para desligá-lo de volta. O DarkHub tenta de novo a cada busca.", "Windows Update stayed on since the last search, because it could not be turned back off. DarkHub tries again at each search."));
            ui.add_space(6.0);
        }
        let mut todo = None;
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            // when it did not answer, the card below has the same button
            let silent = matches!(self.s.wu, Some(Wu::Offline | Wu::Failed(_))) && !self.look.running();
            if !silent {
                ui::at_right(ui, |ui| if ui::small(ui, t.tx("O Windows Update não funciona?", "Windows Update not working?")).clicked() && !self.busy() {
                    todo = Some(Act::Open(Window::Diagnosis(Default::default(), None)));
                });
            }
            ui.horizontal_wrapped(|ui| self.sources(ui, t));
        });
        ui.add_space(6.0);
        self.windows_update(ui, t, &mut todo);

        let looking = self.look.running();
        let missing: Vec<&Device> = self.s.devices.iter().filter(|d| !looking && d.needs() && !self.s.items.iter().any(|i| i.on.contains(&d.id))).collect();
        let (shown, ignored): (Vec<&Item>, Vec<&Item>) = self.s.items.iter().partition(|i| !self.choices.ignores(i));
        let old: Vec<&Item> = self.s.old.iter().filter(|i| looking && !self.choices.ignores(i)).collect();
        let (mut flip, many) = (None, shown.len() + old.len() > 1);
        for i in &shown {
            self.offer_row(ui, t, i, many, &mut flip, &mut todo);
        }
        for d in &missing {
            self.missing_row(ui, t, d, &mut todo);
        }
        if !old.is_empty() {
            // of the last time: they wait for their source, and cannot be pressed
            ui.scope(|ui| {
                ui.multiply_opacity(0.42);
                ui.disable();
                for i in old {
                    self.offer_row(ui, t, i, many, &mut None, &mut None);
                }
            });
        } else if looking {
            for _ in shown.len()..3 {
                ui::skeleton(ui, vec2(ui.available_width(), ROW));
            }
        } else if shown.is_empty() && missing.is_empty() {
            self.none(ui, t, &mut todo);
        }
        let ignored = ignored.len();
        if let Some(id) = flip && !self.flipped.remove(&id) {
            self.flipped.insert(id);
        }
        ui.add_space(6.0);
        self.intel(ui, t, &mut todo);
        ui.horizontal_wrapped(|ui| {
            if self.undoable && ui::act(ui, "Undo2", t.tx("Desligar de novo os serviços que o reparo ligou", "Turn the services that the repair switched on off again"), !self.busy()).clicked() {
                todo = Some(Act::Change(Busy::new("desligar os serviços do Windows Update", "turning the Windows Update services off"), Box::new(|| repair::put_back().map(|()| Did::UpdateOffAgain))));
            }
            if ignored > 0 {
                let text = count(ignored, t.tx("Mostrar o driver ignorado", "Show the ignored driver"), t.tx("drivers ignorados: mostrar", "ignored drivers: show"));
                if ui::act(ui, "Eye", &text, true).clicked() {
                    todo = Some(Act::ShowIgnored);
                }
            }
        });

        let picked: Vec<Item> = self.s.items.iter().filter(|i| self.picked(i)).cloned().collect();
        if many && !self.s.items.is_empty() {
            let all = picked.len() == self.s.asks(&self.choices) && picked.iter().all(Item::wanted) && picked.len() > 1;
            let size: u64 = picked.iter().map(|i| i.size).sum();
            ui::dock(ui, "drivers", |ui| {
                ui::at_right(ui, |ui| {
                    let text = if all { t.tx("Instalar tudo ({n})", "Install all ({n})") } else if picked.len() == 1 { t.tx("Instalar", "Install") } else { t.tx("Instalar ({n})", "Install ({n})") };
                    if ui::go(ui, "Download", &text.replace("{n}", &picked.len().to_string()), !picked.is_empty() && !self.busy()).clicked() {
                        todo = Some(Act::Ask(picked.clone()));
                    }
                });
                let what = if picked.is_empty() { t.tx("Nenhum driver marcado", "No driver chosen").to_string() } else { count(picked.len(), t.tx("1 driver marcado", "1 driver chosen"), t.tx("drivers marcados", "drivers chosen")) };
                let down = if size > 0 { t.tx("{n} para baixar", "{n} to download").replace("{n}", &t.bytes(size as f64)) } else { String::new() };
                ui.add(egui::Label::new(RichText::new(line([what.as_str(), &down])).size(13.0).color(P.soft)).truncate());
            });
        }
        todo
    }

    pub(super) fn picked(&self, i: &Item) -> bool {
        !self.choices.ignores(i) && i.wanted() != self.flipped.contains(&i.id)
    }

    // ---- who was asked

    pub(super) fn answers(&self, t: &I18n) -> Vec<(Source, Answer)> {
        let s = &self.s;
        let looking = self.look.running();
        let has = |v: Vendor, needs: bool| s.devices.iter().any(|d| d.gpu == Some(v) && (d.needs() || !needs));
        let mut l = vec![];
        let mut add = |of: Source, asked: bool, bad: Option<Answer>, at: String| if asked {
            let n = s.items.iter().filter(|i| i.source == of).count();
            l.push((of, if looking && !s.answered(of) { Answer::Waiting(at) } else if s.was_cut(of) { Answer::Stopped } else if let Some(b) = bad { b } else if looking && !s.ready(of) { Answer::Waiting(String::new()) } else if n > 0 { Answer::New(n) } else { Answer::Nothing }));
        };
        let silent = |v: Vendor| s.errors.iter().any(|e| e.0 == v && !e.1.ends_with(crate::driver::search::NO_NEWER)).then_some(Answer::Silent);
        add(Source::Maker(Vendor::Nvidia), has(Vendor::Nvidia, false), silent(Vendor::Nvidia), String::new());
        add(Source::Update, !s.devices.is_empty(), match &s.wu {
            None | Some(Wu::Ok | Wu::Stopped) => None,
            Some(Wu::Blocked(_)) => Some(Answer::Off),
            Some(Wu::Offline | Wu::Failed(_)) => Some(Answer::Silent),
        }, String::new());
        add(Source::Maker(Vendor::Amd), has(Vendor::Amd, true), silent(Vendor::Amd), String::new());
        add(Source::Maker(Vendor::Intel), s.intel().is_some(), Some(Answer::Browser), String::new());
        let (n, all) = s.looking;
        add(Source::Catalog, all > 0 || s.catalog_error.is_some(), s.catalog_error.as_ref().map(|_| Answer::Silent), if all > 0 { t.tx("{n} de {all}", "{n} of {all}").replace("{n}", &n.to_string()).replace("{all}", &all.to_string()) } else { String::new() });
        l
    }
    fn sources(&self, ui: &mut Ui, t: &I18n) {
        for (s, a) in self.answers(t) {
            let (icon, color, text) = match &a {
                Answer::Waiting(at) => ("", P.muted, if at.is_empty() { t.tx("perguntando", "asking").to_string() } else { at.clone() }),
                Answer::New(1) => ("DownloadCloud", P.corona, t.tx("1 novo", "1 new").into()),
                Answer::New(n) => ("DownloadCloud", P.corona, t.tx("{n} novos", "{n} new").replace("{n}", &n.to_string())),
                Answer::Nothing => ("Check", P.ok, t.tx("nada novo", "nothing new").into()),
                Answer::Off => ("Power", P.muted, t.tx("desligado", "turned off").into()),
                Answer::Silent => ("AlertTriangle", P.warn, t.tx("não respondeu", "no answer").into()),
                Answer::Stopped => ("Ban", P.muted, t.tx("não terminou", "not finished").into()),
                Answer::Browser => ("ExternalLink", P.muted, t.tx("pelo navegador", "in the browser").into()),
            };
            ui.spacing_mut().item_spacing.x = 7.0;
            let name = ui.painter().layout_no_wrap(source(t, s).into(), theme::medium(13.0), P.text);
            let text = ui.painter().layout_no_wrap(text, FontId::proportional(12.5), P.muted);
            // a source stays whole: in a narrow window the rest goes to a second line
            if ui.available_size_before_wrap().x < name.size().x + text.size().x + 34.0 {
                ui.end_row();
            }
            if icon.is_empty() { ui::spinner(ui) } else { ui::icon(ui, icon, 16.0, color) };
            ui.label(name);
            let r = ui.label(text);
            if a == Answer::Silent {
                r.on_hover_text(self.silence(t, s));
            }
            ui.add_space(14.0);
        }
    }
    /// Why a source did not answer.
    fn silence(&self, t: &I18n, s: Source) -> String {
        match (s, &self.s.wu) {
            (Source::Maker(v), _) => self.s.errors.iter().filter(|e| e.0 == v).map(|e| why(t, &e.1)).collect::<Vec<_>>().join("\n"),
            (Source::Catalog, _) => self.s.catalog_error.as_ref().map_or(String::new(), |e| why(t, e)),
            (Source::Update, Some(Wu::Failed(e))) => why(t, e),
            (Source::Update, _) => t.tx("Sem conexão com o Windows Update", "No connection to Windows Update").into(),
        }
    }

    /// Windows Update off or silent, and the way out.
    fn windows_update(&self, ui: &mut Ui, t: &I18n, todo: &mut Option<Act>) {
        let free = !self.busy() && !self.look.running();
        let (title, text, unlock) = match self.s.wu.as_ref().filter(|_| !self.look.running()) {
            None | Some(Wu::Ok | Wu::Stopped) => return,
            Some(Wu::Offline) => (t.tx("Sem conexão com o Windows Update", "No connection to Windows Update"), format!("{} {}", t.tx("Confira a internet.", "Check the internet."), by_phone(t)), false),
            Some(Wu::Failed(e)) => (t.tx("O Windows Update não respondeu", "Windows Update did not answer"), why(t, e), false),
            Some(Wu::Blocked(b)) => {
                let l: Vec<&str> = b.iter().map(|b| t.t(match b {
                    Blocker::Service => "drvx.wu.blocker.serviceDisabled",
                    Blocker::Drivers => "drvx.wu.blocker.driversExcluded",
                    Blocker::Internet => "drvx.wu.blocker.noInternetLocations",
                })).collect();
                (t.t("drvx.wu.blocked.title"), format!("{}. {}", l.join(". "), t.tx("O DarkHub pode ligá-lo por um momento só para procurar, e devolve tudo como estava no final.", "DarkHub can turn it on for a moment only to search, and puts everything back at the end.")), true)
            }
        };
        ui::card(ui, |ui| ui::setting(ui, "Cloud", title, &text, |ui| {
            if unlock {
                let main = self.s.items.is_empty();
                let text = t.t("drvx.wu.unlock");
                if if main { ui::go(ui, "Power", text, free) } else { ui::act(ui, "Power", text, free) }.clicked() {
                    *todo = Some(Act::Look(true));
                }
            } else if ui::act(ui, "Search", t.tx("Descobrir o motivo", "Find out why"), free).clicked() {
                *todo = Some(Act::Open(Window::Diagnosis(Default::default(), None)));
            }
        }));
        ui.add_space(8.0);
    }

    /// Nothing to install: only the ones who answered are named.
    fn none(&self, ui: &mut Ui, t: &I18n, todo: &mut Option<Act>) {
        let l: Vec<&str> = self.answers(t).into_iter().filter(|a| a.1.heard()).map(|a| source(t, a.0)).collect();
        if l.is_empty() || self.s.incomplete() {
            let (icon, title, text) = if self.s.incomplete() {
                ("Search", t.tx("Busca interrompida", "Search stopped"), t.tx("Ainda faltava ouvir parte das fontes.", "Some of the sources had not answered yet."))
            } else {
                ("Cloud", t.tx("Nenhuma fonte respondeu", "No source answered"), t.tx("Confira a internet e procure de novo.", "Check the internet and look again."))
            };
            ui::empty(ui, icon, title, text, |ui| {
                if ui::act(ui, "RefreshCw", t.tx("Procurar de novo", "Look again"), !self.busy()).clicked() {
                    *todo = Some(Act::Look(false));
                }
            });
            return;
        }
        let who = match l.split_last() {
            Some((last, rest)) if !rest.is_empty() => format!("{} {} {last}", rest.join(", "), t.tx("e", "and")),
            _ => l.concat(),
        };
        let title = if self.s.items.is_empty() { t.tx("Nenhum driver mais novo", "No newer driver") } else { t.tx("Nada além do que você ignorou", "Nothing besides what you ignored") };
        ui::empty(ui, "CheckCircle2", title, &t.tx("Resposta de {who} para os dispositivos deste PC.", "Answer of {who} for the devices of this PC.").replace("{who}", &who), |_| {});
    }

    // ---- the list

    /// `many`: they can be chosen, and one button for all of them is below. Alone, its own button is the main one.
    fn offer_row(&self, ui: &mut Ui, t: &I18n, i: &Item, many: bool, flip: &mut Option<String>, todo: &mut Option<Act>) {
        let on = self.picked(i);
        let d = self.s.devices.iter().find(|d| i.on.contains(&d.id));
        let name = if i.device.is_empty() { &i.title } else { &i.device };
        let size = if i.size > 0 { t.bytes(i.size as f64) } else { String::new() };
        let about = line([brings(i).as_str(), source(t, i.source), &size, &date(t, &i.date)]);
        let r = plate_row(ui, &i.id, name, many.then_some(on), |ui| {
            ui::at_right(ui, |ui| {
                let b = ui::icon_button(ui, "MoreVertical", &format!("{}: {name}", t.tx("Mais opções", "More")));
                if let Some(a) = egui::Popup::menu(&b).show(|ui| self.offer_menu(ui, t, i, d)).and_then(|r| r.inner) {
                    *todo = Some(a);
                }
                let b = if many { ui::act } else { ui::go }(ui, "Download", t.tx("Instalar", "Install"), !self.busy());
                b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{} {name}", t.tx("Instalar", "Install"))));
                if b.clicked() {
                    *todo = Some(Act::Ask(vec![i.clone()]));
                }
                ui.add_space(4.0);
                let (text, c) = if !i.fixes.is_empty() { (t.tx("Sem driver", "No driver"), P.bad) } else if i.firmware { (t.tx("Firmware", "Firmware"), P.warn) } else if i.alternative { (t.tx("Outra opção", "Another option"), P.muted) } else { ("", P.muted) };
                if !text.is_empty() {
                    let tip = if i.firmware { t.tx("Grava no próprio aparelho e não dá para desfazer. Só instale se precisar.", "It is written into the device itself and cannot be undone. Only install it if you need it.") } else if i.alternative { t.tx("Outra fonte tem o mesmo driver e é a melhor escolha.", "Another source has the same driver and is the better choice.") } else { "" };
                    let r = ui::badge(ui, text, c);
                    if !tip.is_empty() {
                        r.on_hover_text(tip);
                    }
                }
            });
            // a second one makes room for the checks
            let room = motion::to(ui.ctx(), ui.scope_id().with((&i.id, "check")), if many { 22.0 } else { 0.0 }, motion::BASE);
            if many && room > 16.0 {
                let mut look = on;
                let c = ui.add(ui::Check::new(&mut look, ""));
                c.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, name));
                if c.clicked() {
                    *flip = Some(i.id.clone());
                }
            } else {
                ui.add_space(room);
            }
            face(ui, d.map_or("Puzzle", areas::picture), name, &about);
        });
        if many && r.clicked() {
            *flip = Some(i.id.clone());
        }
    }
    fn offer_menu(&self, ui: &mut Ui, t: &I18n, i: &Item, d: Option<&Device>) -> Option<Act> {
        let mut todo = None;
        ui.set_width(200.0);
        if !i.notes.is_empty() && pc::entry(ui, "FileText", t.tx("O que mudou", "What changed"), true) {
            sys::open_url(&i.notes);
        }
        if let Some(d) = d && pc::entry(ui, "Info", t.tx("Ver o dispositivo", "See the device"), true) {
            todo = Some(Act::Area(kind(d), Some(d.id.clone())));
        }
        if !i.recommended && pc::entry(ui, "EyeOff", t.tx("Ignorar esta versão", "Ignore this version"), true) {
            todo = Some(Act::Ignore(Choices::key(i)));
        }
        todo
    }
    /// Nobody has a driver for it.
    fn missing_row(&self, ui: &mut Ui, t: &I18n, d: &Device, todo: &mut Option<Act>) {
        let r = plate_row(ui, &d.id, &d.name, Some(false), |ui| {
            ui::at_right(ui, |ui| {
                let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                ui::chevron(ui, r.center(), 0.0, P.muted);
                ui::badge(ui, &reason(t, d), P.bad);
            });
            face(ui, areas::picture(d), &d.name, &self.nobody(t, d));
        });
        if r.clicked() {
            *todo = Some(Act::Area(kind(d), Some(d.id.clone())));
        }
    }

    /// Who was asked about a device that is left without a driver, and where to look next.
    pub(super) fn nobody(&self, t: &I18n, d: &Device) -> String {
        let who = match (self.s.wu == Some(Wu::Ok), self.s.catalog_error.is_none()) {
            _ if self.s.incomplete() => t.tx("A busca parou antes de achar um driver para ele.", "The search stopped before it found a driver for it."),
            (true, true) => t.tx("Nenhuma fonte tem driver para ele.", "No source has a driver for it."),
            (true, false) => t.tx("O Windows Update não tem driver para ele.", "Windows Update has no driver for it."),
            (false, true) if self.s.looking.1 > 0 => t.tx("O catálogo da Microsoft não tem driver para ele.", "The Microsoft catalogue has no driver for it."),
            _ => t.tx("Nenhuma fonte respondeu por ele.", "No source answered for it."),
        };
        // what is plugged in did not come with the PC
        let site = if d.id.starts_with("USB") || d.id.starts_with("BTH") { t.tx("O site do fabricante do aparelho costuma ter.", "The device maker's site usually has it.") } else { t.tx("O site do fabricante do PC ou da placa-mãe costuma ter.", "The PC or motherboard maker's site usually has it.") };
        format!("{who} {site}")
    }

    /// Intel's server refuses programs: the person downloads, and DarkHub checks and installs.
    fn intel(&mut self, ui: &mut Ui, t: &I18n, todo: &mut Option<Act>) {
        if let Some((f, size)) = self.updates.file.poll() {
            let i = self.s.add_intel(&f, size);
            self.updates.wrong = i.is_none();
            if let Some(i) = i {
                *todo = Some(Act::Ask(vec![i]));
            }
        }
        let Some(url) = self.s.intel() else { return };
        ui::card(ui, |ui| {
            ui::setting(ui, "Chip", t.tx("Driver de vídeo da Intel", "Intel graphics driver"), t.tx("A Intel só entrega o mais novo pelo navegador. Baixe o arquivo gfx_win na página e escolha-o aqui: o DarkHub confere a assinatura e instala.", "Intel only delivers its newest one through a browser. Download the gfx_win file from the page and choose it here: DarkHub checks the signature and installs it."), |ui| {
                if ui::act(ui, "FolderOpen", t.tx("Instalar o arquivo", "Install the file"), !self.busy() && !self.updates.file.running()).clicked() {
                    self.updates.file.open(ui.ctx(), |d| {
                        let f = d.add_filter("gfx_win", &["exe"]).pick_file()?;
                        let size = f.metadata().map_or(0, |m| m.len());
                        Some((f, size))
                    });
                }
                if ui::act(ui, "ExternalLink", t.tx("Abrir a página", "Open the page"), true).clicked() {
                    sys::open_url(url);
                }
            });
            if self.updates.wrong {
                ui::notice(ui, P.bad, t.tx("Este não é o pacote de vídeo da Intel. O nome dele começa com gfx_win_.", "This is not Intel's graphics package. Its name starts with gfx_win_."));
            }
        });
        ui.add_space(6.0);
    }

    // ---- the installation

    fn progress(&mut self, ui: &mut Ui, t: &I18n) -> Option<Act> {
        let (live, log) = {
            let l = self.live.lock().unwrap_or_else(|e| e.into_inner());
            (l.items.clone(), l.log.join("\n"))
        };
        let mut todo = None;
        ui::card(ui, |ui| {
            let end = self.outcome.as_ref().map(|o| verdict(t, o));
            head(ui, 52.0, |ui| {
                ui::at_right(ui, |ui| match &end {
                    None => if !live.contains_key(BEGUN) && ui::act(ui, "X", t.tx("Cancelar", "Cancel"), !self.cancel.load(Relaxed)).clicked() {
                        self.cancel.store(true, Relaxed);
                    },
                    Some(_) => if ui::act(ui, "ArrowLeft", t.tx("Voltar para a lista", "Back to the list"), true).clicked() {
                        todo = Some(Act::Tab(Tab::Updates));
                    },
                });
                let tint = ui::here(ui.ctx()).tint;
                ui::glyph(ui, end.as_ref().map_or("Download", |e| e.icon), end.as_ref().map_or(tint, |e| e.color), 52.0);
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add_space(5.0);
                    let title = end.as_ref().map_or_else(|| if self.items.len() == 1 { t.tx("Instalando 1 driver", "Installing 1 driver").to_string() } else { t.tx("Instalando {n} drivers", "Installing {n} drivers").replace("{n}", &self.items.len().to_string()) }, |e| e.title.clone());
                    ui.label(RichText::new(title).font(theme::semibold(17.0)).color(P.strong));
                    let text = end.as_ref().map_or_else(|| t.tx("Você pode usar o PC. A tela pode piscar por alguns segundos.", "You can go on using the PC. The screen may flicker for a few seconds.").to_string(), |e| e.lines.join("\n"));
                    ui.add(egui::Label::new(RichText::new(text).size(13.0).color(P.muted)).wrap());
                });
            });
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.y = 4.0;
            if let Some((s, _)) = live.get("restore") {
                let (text, c) = match s {
                    Status::Failed => (t.tx("não deu para criar", "could not be made"), P.bad),
                    Status::Done => (t.tx("criado", "made"), P.ok),
                    _ => (t.tx("criando", "being made"), P.soft),
                };
                step(ui, "LifeBuoy", t.tx("Ponto de restauração", "Restore point"), text, c, None, !matches!(s, Status::Failed | Status::Done));
                ui.add_space(2.0);
            }
            let cancelled = matches!(&self.outcome, Some(Err(e)) if e == CANCELLED);
            for i in &self.items {
                let (s, d) = live.get(&i.id).cloned().unwrap_or((Status::Queued, String::new()));
                let (text, c) = match s {
                    // it ended, so nothing is on its way any more
                    _ if cancelled || d == CANCELLED => (t.tx("não instalado", "not installed").into(), P.muted),
                    Status::Queued | Status::Downloading(..) | Status::Checking if end.is_some() => (t.tx("não instalado", "not installed").into(), P.muted),
                    Status::Installing if end.is_some() => (t.tx("não terminou", "did not finish").into(), P.muted),
                    Status::Failed if !d.is_empty() => (why(t, &d), P.bad),
                    _ => status(t, s),
                };
                let part = match s {
                    Status::Downloading(n, Some(all)) if all > 0 && end.is_none() => Some((n as f64 / all as f64) as f32),
                    _ => None,
                };
                let dev = self.s.devices.iter().find(|d| i.on.contains(&d.id));
                let name = line([if i.device.is_empty() { &i.title } else { &i.device }, i.version.as_str()]);
                ui.scope(|ui| {
                    if s == Status::Queued && end.is_none() {
                        ui.multiply_opacity(0.5);
                    }
                    step(ui, dev.map_or("Puzzle", areas::picture), &name, &text, c, part, self.installing && matches!(s, Status::Downloading(..) | Status::Checking | Status::Installing));
                });
            }
            if let Some((Status::Failed, e)) = live.get("Windows Update") {
                ui::help(ui, &line([t.tx("O Windows Update não voltou a ficar desligado", "Windows Update could not be turned back off"), e.as_str()]));
            }
            let undo = matches!(&self.outcome, Some(Ok(o)) if o.restore.is_some() && o.installed + o.opened > 0);
            // the update service itself may be what is broken
            let ask = end.is_some() && !cancelled && self.items.iter().any(|i| i.source == Source::Update && live.get(&i.id).is_some_and(|l| l.0 == Status::Failed && l.1 != NOT_FOR_DEVICE));
            if undo || ask {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if undo && ui::act(ui, "Undo2", t.tx("Desfazer pela Restauração do Sistema", "Undo with System Restore"), !self.busy()).clicked() {
                        sys::open_path(&crate::driver::system32("rstrui.exe"));
                    }
                    if ask && ui::act(ui, "Search", t.tx("Descobrir o motivo", "Find out why"), !self.busy()).clicked() {
                        todo = Some(Act::Open(Window::Diagnosis(Default::default(), None)));
                    }
                });
            }
        });
        if !log.is_empty() {
            ui.add_space(6.0);
            ui::fold(t.tx("Registro", "Log")).id_salt("driver log").show(ui, |ui| {
                if ui::act(ui, "Copy", t.tx("Copiar", "Copy"), true).clicked() {
                    ui.ctx().copy_text(log.clone());
                }
                ui.add(egui::Label::new(RichText::new(&log).font(theme::mono(11.5)).color(P.muted)).wrap());
            });
        }
        todo
    }
}

const ROW: f32 = 68.0;
/// A line of the list, on a plate of its own. `on`: all of it can be pressed, and whether it is chosen.
fn plate_row(ui: &mut Ui, id: &str, name: &str, on: Option<bool>, add: impl FnOnce(&mut Ui)) -> egui::Response {
    let (_, r) = ui.allocate_space(vec2(ui.available_width(), ROW));
    let resp = ui.interact(r, ui.scope_id().with(id), if on.is_some() { Sense::click() } else { Sense::hover() });
    if let Some(on) = on {
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
    }
    ui::surface(ui, r, &resp, ui::here(ui.ctx()).tint, false);
    add(&mut ui.new_child(egui::UiBuilder::new().id_salt((id, "in")).max_rect(r.shrink2(vec2(16.0, 4.0))).layout(Layout::left_to_right(Align::Center))));
    resp
}
/// The picture of the device, and the two lines.
fn face(ui: &mut Ui, icon: &'static str, name: &str, line: &str) {
    let tint = ui::here(ui.ctx()).tint;
    ui::glyph(ui, icon, tint, 40.0);
    ui.add_space(6.0);
    ui::lines(ui, name, line);
}

/// One item on its way.
fn step(ui: &mut Ui, icon: &'static str, name: &str, text: &str, color: Color32, part: Option<f32>, going: bool) {
    // why something failed may take more than one line
    let text = ui.painter().layout(text.into(), FontId::proportional(12.0), color, ui.available_width() - 100.0);
    let tall = text.size().y + if part.is_some() { 45.0 } else { 35.0 };
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
    let mut ui = ui.new_child(egui::UiBuilder::new().id_salt(name).max_rect(r.shrink2(vec2(6.0, 2.0))).layout(Layout::left_to_right(Align::Center)));
    ui::at_right(&mut ui, |ui| if going { ui::spinner(ui); });
    let tint = ui::here(ui.ctx()).tint;
    ui::glyph(&mut ui, icon, tint, 36.0);
    ui.add_space(6.0);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.add_space(if part.is_some() { 5.0 } else { 6.0 });
        ui.add(egui::Label::new(RichText::new(name).font(theme::medium(13.0)).color(P.text)).truncate());
        ui.label(text);
        if let Some(f) = part {
            ui.add_space(3.0);
            let wide = ui.available_width();
            ui::bar(ui, f, P.corona, wide);
        }
    });
}

/// How it ended, and what is left to do.
pub(super) struct Verdict {
    pub icon: &'static str,
    pub color: Color32,
    pub title: String,
    pub lines: Vec<String>,
}
pub(super) fn verdict(t: &I18n, r: &Result<Outcome, String>) -> Verdict {
    let nothing = t.tx("Nada foi instalado", "Nothing was installed");
    let o = match r {
        Err(e) if e == CANCELLED => return Verdict { icon: "Ban", color: P.muted, title: t.tx("Cancelado", "Cancelled").into(), lines: vec![format!("{nothing}.")] },
        // its thread died: what it had already done, nobody knows
        Err(e) if e == "--" => return Verdict { icon: "AlertTriangle", color: P.bad, title: t.tx("A instalação parou no meio", "The installation stopped halfway").into(), lines: vec![t.tx("Procure de novo para ver o que ficou instalado.", "Look again to see what was installed.").into()] },
        Err(e) => return Verdict { icon: "AlertTriangle", color: P.bad, title: nothing.into(), lines: vec![why(t, e)] },
        Ok(o) => o,
    };
    let all = o.installed + o.kept + o.gone + o.failed;
    let (icon, color, title) = if o.opened > 0 {
        ("AppWindow", P.warn, t.tx("Termine na janela que abriu", "Finish in the window that opened").to_string())
    } else if o.installed > 0 {
        let title = if o.installed < all { t.tx("{n} de {all} drivers instalados", "{n} of {all} drivers installed").replace("{n}", &o.installed.to_string()).replace("{all}", &all.to_string()) } else { count(all, t.tx("Driver instalado", "Driver installed"), t.tx("drivers instalados", "drivers installed")) };
        (if o.failed > 0 { "AlertTriangle" } else { "CheckCircle2" }, if o.failed > 0 { P.warn } else { P.ok }, title)
    } else if o.failed > 0 {
        ("AlertTriangle", P.bad, nothing.into())
    } else if o.kept > 0 {
        ("Info", P.soft, t.tx("O Windows manteve o driver atual", "Windows kept the current driver").into())
    } else {
        ("Info", P.soft, t.tx("O Windows Update não oferece mais este item", "Windows Update no longer offers this item").into())
    };
    let mut lines = vec![];
    if o.opened > 0 {
        lines.push(t.tx("O instalador do fabricante está aberto. O driver só muda quando você terminar nele.", "The maker's installer is open. The driver only changes when you finish there.").into());
    }
    if o.kept > 0 {
        lines.push(t.tx("Onde o Windows manteve o driver atual, ele é igual ou melhor.", "Where Windows kept the current driver, it is as good or better.").into());
    }
    if o.gone > 0 {
        lines.push(t.tx("Procure de novo para ver a lista de agora.", "Look again to see the list as it is now.").into());
    }
    if o.via_catalog > 0 {
        lines.push(t.t("drvx.done.viaCatalog").replace("{n}", &o.via_catalog.to_string()));
    }
    if o.reboot {
        lines.push(t.tx("Reinicie o PC para terminar.", "Restart the PC to finish.").into());
    }
    match o.devices.iter().filter(|d| d.needs()).count() {
        0 => {}
        1 => lines.push(t.tx("Ainda há 1 dispositivo sem driver.", "1 device still has no driver.").into()),
        n => lines.push(t.tx("Ainda há {n} dispositivos sem driver.", "{n} devices still have no driver.").replace("{n}", &n.to_string())),
    }
    Verdict { icon, color, title, lines }
}
