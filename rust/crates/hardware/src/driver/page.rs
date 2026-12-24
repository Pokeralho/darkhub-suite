use super::camera::{self, Issue};
use super::plan::{Blocker, Device, Item, Reason, Source, Vendor, board_partner, hint};
use super::{NO_NEWER, NOT_FOR_DEVICE, Options, Outcome, Search, Status, Wu, find, install, left_on, lock};
use dh_core::Cx;
use dh_core::i18n::I18n;
use dh_core::proc::Busy;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use eframe::egui::{self, RichText, Ui};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Live {
    items: HashMap<String, (Status, String)>,
    log: Vec<String>,
}
#[derive(Default)]
pub struct Page {
    search: Job<Search>,
    data: Option<Arc<Search>>,
    failed: bool,
    picked: Vec<String>,
    unlocked: bool,
    no_restore: bool,
    clean: bool,
    asking: Option<Vec<String>>,
    wrong_file: bool,
    work: Job<Result<Outcome, String>>,
    live: Arc<Mutex<Live>>,
    cancel: Arc<AtomicBool>,
    outcome: Option<Result<Outcome, String>>,
    camera: Option<camera::State>,
    camera_read: Job<camera::State>,
    camera_work: Job<Result<(), String>>,
    camera_said: Option<Result<(), String>>,
    /// The last camera job was the undo.
    camera_undone: bool,
    /// Puts Windows Update back after a DarkHub that closed halfway.
    relock: Job<()>,
    /// Windows Update is still on because of DarkHub.
    left_on: bool,
    to_top: bool,
}

fn dim(s: impl Into<String>) -> RichText {
    RichText::new(s).size(11.5).color(P.muted)
}
fn final_status(s: Status) -> bool {
    !matches!(s, Status::Queued | Status::Downloading(..) | Status::Checking | Status::Installing)
}
fn status_text<'a>(t: &'a I18n, s: Status) -> &'a str {
    t.t(match s {
        Status::Queued => "drvx.st.start",
        Status::Downloading(..) => "drvx.st.downloading",
        Status::Checking => "drvx.st.verifying",
        Status::Installing => "drvx.st.installing",
        Status::Done => "drvx.st.ok",
        Status::Reboot => "drvx.st.reboot",
        Status::Skipped => return t.tx("o Windows já tem o melhor driver", "Windows already has the best driver"),
        Status::Failed => "drvx.st.failed",
        Status::Opened => "drvx.st.launched",
    })
}
fn source<'a>(t: &'a I18n, s: Source) -> &'a str {
    t.t(match s {
        Source::Update => "drvx.src.wu",
        Source::Catalog => "drvx.src.catalog",
        Source::Maker(Vendor::Nvidia) => "drvx.src.nvidia",
        Source::Maker(Vendor::Amd) => "drvx.src.amd",
        Source::Maker(Vendor::Intel) => "drvx.src.intel",
    })
}
fn why(t: &I18n, d: &Device) -> String {
    match d.reason {
        Some(Reason::NoDriver) => t.t("drvx.reason.noDriver").replace("{code}", &d.code.to_string()),
        Some(Reason::Error) => t.t("drvx.reason.driverError").replace("{code}", &d.code.to_string()),
        Some(Reason::Generic) => t.t("drvx.reason.genericGpu").into(),
        Some(Reason::Restart) => t.t("drvx.reason.restart").into(),
        None => String::new(),
    }
}
fn problem(t: &I18n, i: &Issue) -> String {
    match i {
        Issue::NoCamera => t.t("driver.camera.none").into(),
        Issue::Device(n, 22) => format!("{n}: {}", t.tx("desligada no Gerenciador de Dispositivos.", "turned off in the Device Manager.")),
        Issue::Device(n, c) => format!("{n}: {}", t.tx("driver ausente ou com erro (código {c}). O reparo não resolve isso: procure o driver.", "driver missing or failing (code {c}). The repair does not solve this: look for the driver.").replace("{c}", &c.to_string())),
        Issue::Service(n) => t.tx("Serviço {n} desativado.", "Service {n} is disabled.").replace("{n}", n),
        Issue::Denied => t.tx("Acesso à câmera negado nas configurações de privacidade.", "Camera access is denied in the privacy settings.").into(),
        Issue::DeniedDesktop => t.tx("Apps de desktop (navegadores, Discord) sem permissão de câmera.", "Desktop apps (browsers, Discord) may not use the camera.").into(),
        Issue::Policy => t.tx("Uma política bloqueia o acesso dos apps à câmera.", "A policy blocks apps from the camera.").into(),
        Issue::CameraOff => t.tx("Uma política desativa a câmera.", "A policy turns the camera off.").into(),
        Issue::CapturePolicy => t.tx("Uma política bloqueia a captura de tela pelos apps.", "A policy blocks screen capture by apps.").into(),
        Issue::SnippingTool => t.tx("Uma política desativa a Ferramenta de Captura.", "A policy turns the Snipping Tool off.").into(),
        Issue::Usb(n) => t.tx("{n} dispositivo(s) USB com falha (código 43): reconecte a câmera depois do reparo.", "{n} USB device(s) failing (code 43): reconnect the camera after the repair.").replace("{n}", &n.to_string()),
    }
}

fn search(unlock: bool) -> impl FnOnce() -> Search {
    move || {
        // closing now would leave Windows Update on until the next start
        let _busy = unlock.then(|| Busy::new("a busca no Windows Update, que está ligado só para isso", "the Windows Update search, which is on only for this"));
        find(unlock)
    }
}

impl Page {
    fn look(&mut self, ctx: &egui::Context, unlock: bool) {
        (self.outcome, self.failed) = (None, false);
        self.unlocked |= unlock;
        self.search.start(ctx, search(unlock));
    }

    fn run(&mut self, ctx: &egui::Context, ids: Vec<String>) {
        let Some(data) = self.data.clone() else { return };
        let o = Options { restore: !self.no_restore, clean: self.clean, unlock: self.unlocked };
        self.outcome = None;
        self.live = Default::default();
        self.cancel = Default::default();
        let (live, cancel, c) = (self.live.clone(), self.cancel.clone(), ctx.clone());
        self.work.start(ctx, move || {
            // closing in the middle of a driver change can leave a device without one
            let _busy = Busy::new("a instalação de um driver", "a driver installation");
            let emit = |id: &str, s: Status, d: &str| {
                let mut l = live.lock().unwrap_or_else(|e| e.into_inner());
                let same = l.items.get(id).is_some_and(|o| std::mem::discriminant(&o.0) == std::mem::discriminant(&s));
                if !same || !d.is_empty() {
                    let title = data.items.iter().find(|i| i.id == id).map_or(id, |i| &i.title);
                    let line = format!("{}  {title}  {}  {d}", chrono::Local::now().format("%H:%M:%S"), format!("{s:?}").split('(').next().unwrap_or(""));
                    l.log.push(line);
                }
                l.items.insert(id.into(), (s, d.into()));
                c.request_repaint_after(std::time::Duration::from_millis(100));
            };
            install(&data, &ids, o, &cancel, &emit)
        });
    }

    fn item(&mut self, ui: &mut Ui, t: &I18n, i: &Item, can: bool) {
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let b = ui::button(ui, t.t("drvx.installOne"), can);
                    b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, can, format!("{} {}", t.t("drvx.installOne"), i.title)));
                    if b.clicked() {
                        self.asking = Some(vec![i.id.clone()]);
                    }
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        let mut on = self.picked.contains(&i.id);
                        if ui.add_enabled(can, dh_core::ui::Check::new(&mut on, RichText::new(&i.title).color(P.strong))).changed() {
                            if on { self.picked.push(i.id.clone()) } else { self.picked.retain(|p| *p != i.id) }
                        }
                        ui.horizontal_wrapped(|ui| {
                            ui.label(dim(source(t, i.source)));
                            if i.recommended {
                                ui.label(RichText::new(t.t("drvx.tag.recommended")).size(11.5).color(P.ok));
                            }
                            if i.alternative {
                                ui.label(dim(t.t("drvx.tag.alternative")));
                            }
                            if i.source == Source::Maker(Vendor::Amd) {
                                ui.label(RichText::new(t.t("drvx.tag.assisted")).size(11.5).color(P.warn));
                            }
                        });
                        let mut l = vec![i.device.clone()];
                        if !i.version.is_empty() {
                            l.push(if i.installed.is_empty() { t.t("drvx.version").replace("{version}", &i.version) } else { t.t("drvx.tag.update").replace("{version}", &i.version).replace("{installed}", &i.installed) });
                        }
                        l.push(i.date.clone());
                        if i.size > 0 {
                            l.push(t.bytes(i.size as f64));
                        }
                        l.retain(|s| !s.is_empty());
                        ui.add(egui::Label::new(dim(l.join(" · "))).wrap());
                        let now = self.live.lock().unwrap_or_else(|e| e.into_inner()).items.get(&i.id).cloned();
                        if let Some((s, d)) = now {
                            let color = if s == Status::Failed { P.bad } else if s == Status::Opened { P.warn } else if final_status(s) { P.ok } else { P.soft };
                            let more = match s {
                                Status::Downloading(d, Some(n)) if n > 0 => {
                                    ui::bar(ui, (d as f64 / n as f64) as f32, P.corona, 280.0);
                                    format!(" {} / {}", t.bytes(d as f64), t.bytes(n as f64))
                                }
                                Status::Downloading(d, _) if d > 0 => format!(" {}", t.bytes(d as f64)),
                                Status::Failed if d == NOT_FOR_DEVICE => format!(": {}", t.tx("este pacote não serviu para o dispositivo", "this package did not fit the device")),
                                Status::Failed => format!(": {d}"),
                                _ => String::new(),
                            };
                            ui.add(egui::Label::new(RichText::new(format!("{}{more}", status_text(t, s))).size(12.0).color(color)).wrap());
                            if s == Status::Failed && let Some(h) = hint(&d) {
                                ui::help(ui, t.t(&format!("drvx.wuHint.{h}")));
                            }
                        }
                    });
                });
            });
        });
    }

    fn missing(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        let (looking, busy) = (self.search.running(), self.work.running());
        let admin = dh_core::sys::elevated();
        ui.horizontal(|ui| {
            ui::section(ui, t.t("drvx.title"));
            if ui::button(ui, t.t(if self.data.is_some() { "drvx.searchAgain" } else { "drvx.search" }), !looking && !busy).clicked() {
                self.look(&ctx, self.unlocked);
            }
        });
        if looking {
            ui.horizontal(|ui| {
                dh_core::ui::spinner(ui);
                ui.label(t.t("drvx.searching"));
            });
            return;
        }
        if self.failed {
            ui::notice(ui, P.bad, t.tx("A busca parou no meio. Tente de novo.", "The search stopped halfway. Try again."));
        }
        let Some(data) = self.data.clone() else { return };
        let need: Vec<&Device> = data.devices.iter().filter(|d| d.needs()).collect();
        if need.is_empty() {
            ui.label(RichText::new(t.t("drvx.allGood")).color(P.ok));
        } else {
            ui.label(RichText::new(t.t("drvx.missingCount").replace("{n}", &need.len().to_string())).color(P.warn));
            for d in need {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&d.name).color(P.strong)).on_hover_text(&d.id);
                    ui.label(dim(why(t, d)));
                });
                match data.items.iter().find(|i| i.recommended && i.fixes.contains(&d.id)) {
                    Some(i) => ui.label(dim(t.t("drvx.covered").replace("{title}", &i.title))),
                    None => ui.label(RichText::new(t.t("drvx.uncovered")).size(11.5).color(P.warn)),
                };
            }
        }
        let mut gate = true; // asked for once
        match &data.wu {
            Wu::Ok => {}
            Wu::Offline => ui::notice(ui, P.warn, t.t("drvx.wu.offline")),
            Wu::Failed(e) => ui::notice(ui, P.warn, &t.t("drvx.wu.error").replace("{error}", e)),
            Wu::Blocked(b) => {
                ui::card(ui, |ui| {
                    ui.label(RichText::new(t.t("drvx.wu.blocked.title")).color(P.warn));
                    ui::help(ui, t.tx("Para procurar no Windows Update, o DarkHub pode ligá-lo por um momento e devolver tudo como estava no final.", "To search Windows Update, DarkHub can turn it on for a moment and put everything back at the end."));
                    for b in b {
                        ui.label(dim(t.t(match b {
                            Blocker::Service => "drvx.wu.blocker.serviceDisabled",
                            Blocker::Drivers => "drvx.wu.blocker.driversExcluded",
                            Blocker::Internet => "drvx.wu.blocker.noInternetLocations",
                        })));
                    }
                    gate = false;
                    if ui::admin_gate(ui, t, "driver") && ui::button(ui, t.t("drvx.wu.unlock"), !busy).clicked() {
                        self.look(&ctx, true);
                    }
                });
            }
        }
        if let Some(e) = &data.catalog_error {
            ui::help(ui, &t.t("drvx.catalog.error").replace("{error}", e));
        }
        for (v, e) in &data.maker_errors {
            if let Some(card) = e.strip_suffix(NO_NEWER) {
                ui::help(ui, &format!("{card}{}", t.tx("a NVIDIA não tem mais driver novo para esta placa.", "NVIDIA has no newer driver for this card.")));
                continue;
            }
            ui::help(ui, &t.t("drvx.vendor.error").replace("{vendor}", v.name()).replace("{error}", e));
        }
        if let Some(url) = data.intel {
            ui.horizontal_wrapped(|ui| {
                ui::help(ui, t.tx("A Intel só entrega o driver mais novo pelo navegador. Baixe o arquivo gfx_win_... na página e escolha-o aqui: o DarkHub confere a assinatura da Intel e instala sem perguntas.", "Intel only delivers its newest driver through a browser. Download the gfx_win_... file from the page and pick it here: DarkHub checks Intel's signature and installs it without questions."));
                if ui::button(ui, t.tx("Abrir a página certa da Intel", "Open the right Intel page"), true).clicked() {
                    dh_core::sys::open_url(url);
                }
                if ui::button(ui, t.tx("Instalar o pacote baixado", "Install the downloaded package"), admin && !busy).clicked()
                    && let Some(f) = rfd::FileDialog::new().add_filter("gfx_win", &["exe"]).pick_file()
                {
                    let mut s = (*data).clone();
                    let id = s.add_intel(&f);
                    self.wrong_file = id.is_none();
                    if let Some(id) = id {
                        self.picked = s.items.iter().filter(|i| i.recommended).map(|i| i.id.clone()).collect();
                        self.data = Some(Arc::new(s));
                        self.asking = Some(vec![id]);
                    }
                }
            });
            if self.wrong_file {
                ui::notice(ui, P.bad, t.tx("Este não é o pacote de vídeo da Intel. O nome dele começa com gfx_win_.", "This is not Intel's graphics package. Its name starts with gfx_win_."));
            }
            if data.items.is_empty() && gate {
                ui::admin_gate(ui, t, "driver");
            }
        }
        if data.items.is_empty() {
            ui::help(ui, t.t("drvx.none"));
            return;
        }
        if gate {
            ui::admin_gate(ui, t, "driver");
        }
        let can = admin && !busy;
        let (main, others): (Vec<&Item>, Vec<&Item>) = data.items.iter().partition(|i| i.recommended || i.alternative || !i.fixes.is_empty());
        if !main.is_empty() {
            ui::section(ui, t.t("drvx.items"));
            main.into_iter().for_each(|i| self.item(ui, t, i, can));
        }
        if !others.is_empty() {
            dh_core::ui::fold(t.t("drvx.others").replace("{n}", &others.len().to_string())).id_salt("others").show(ui, |ui| others.into_iter().for_each(|i| self.item(ui, t, i, can)));
        }
        let mut restore = !self.no_restore;
        ui.add_enabled(can, dh_core::ui::Check::new(&mut restore, t.t("drvx.opt.restorePoint"))).on_hover_text(t.tx("Se a Proteção do Sistema estiver desligada, ela é ligada para isso e continua ligada.", "If System Protection is off, it is turned on for this and stays on."));
        self.no_restore = !restore;
        if data.items.iter().any(|i| matches!(i.source, Source::Maker(Vendor::Nvidia | Vendor::Intel))) {
            ui.add_enabled(can, dh_core::ui::Check::new(&mut self.clean, t.tx("Instalação limpa do driver de vídeo (volta às configurações de fábrica)", "Clean install of the graphics driver (goes back to factory settings)")));
        }
        ui.horizontal_wrapped(|ui| {
            let all: Vec<String> = data.items.iter().filter(|i| i.recommended).map(|i| i.id.clone()).collect();
            if !all.is_empty() && ui::primary(ui, &t.t("drvx.installAll").replace("{n}", &all.len().to_string()), can).clicked() {
                self.asking = Some(all);
            }
            if ui::button(ui, &t.t("drvx.installSelected").replace("{n}", &self.picked.len().to_string()), can && !self.picked.is_empty()).clicked() {
                self.asking = Some(self.picked.clone());
            }
        });
        let title = |id: &String| data.items.iter().find(|i| i.id == *id).map_or(String::new(), |i| i.title.clone());
        if let Some(ids) = self.asking.clone() {
            let mut text = ids.iter().map(title).collect::<Vec<_>>().join("\n");
            text += "\n\n";
            text += t.tx("Só entram pacotes com assinatura digital da Microsoft ou do próprio fabricante. A tela pode piscar ou ficar preta por alguns segundos.", "Only packages signed by Microsoft or by the maker itself are used. The screen may flicker or go black for a few seconds.");
            if ids.iter().any(|i| i.starts_with("wu:")) {
                text = format!("{text}\n{}", t.t("drvx.confirm.wu"));
            }
            if let Some(yes) = ui::confirm(&ctx, t, "driver install", &t.t("drvx.confirm.title").replace("{n}", &ids.len().to_string()), &text, t.t("drvx.confirm.go")) {
                self.asking = None;
                if yes {
                    self.run(&ctx, ids);
                }
            }
        }
    }

    fn result(&mut self, ui: &mut Ui, t: &I18n) {
        let (restore, active, log) = {
            let l = self.live.lock().unwrap_or_else(|e| e.into_inner());
            (l.items.get("restore").cloned(), l.items.values().any(|i| matches!(i.0, Status::Downloading(1.., _))) && l.items.values().all(|i| matches!(i.0, Status::Queued | Status::Downloading(..) | Status::Checking | Status::Failed)), l.log.join("\n"))
        };
        if self.work.running() {
            ui.horizontal(|ui| {
                dh_core::ui::spinner(ui);
                ui.label(t.t("drvx.busy"));
                // once something is being installed, stopping halfway would be worse
                if active && ui::button(ui, t.t("drvx.confirm.cancel"), !self.cancel.load(Relaxed)).clicked() {
                    self.cancel.store(true, Relaxed);
                }
            });
        }
        let undo = |ui: &mut Ui, text: &str| {
            ui.horizontal_wrapped(|ui| {
                ui::help(ui, text);
                if ui::button(ui, t.tx("Desfazer pela Restauração do Sistema", "Undo with System Restore"), !self.work.running()).clicked() {
                    dh_core::sys::open_path(&super::system32("rstrui.exe"));
                }
            });
        };
        match &restore {
            Some((Status::Done, n)) => undo(ui, &t.t("drvx.restore.ok").replace("{n}", n)),
            Some((Status::Failed, e)) => ui::notice(ui, P.bad, &t.t("drvx.restore.failed").replace("{error}", e)),
            Some(_) => {
                ui::help(ui, t.t("drvx.restore.start"));
            }
            // made another time, maybe before a restart
            None => if let Some(p) = self.data.as_ref().and_then(|d| d.restore) {
                undo(ui, &t.tx("Ponto de restauração nº {n}, criado antes da última instalação ({d}).", "Restore point #{n}, made before the last installation ({d}).").replace("{n}", &p.number.to_string()).replace("{d}", &crate::startup_page::day(t, p.at)));
            },
        }
        match &self.outcome {
            Some(Err(e)) if e == "cancelled" => ui::notice(ui, P.warn, t.tx("Cancelado. Nada foi instalado.", "Cancelled. Nothing was installed.")),
            Some(Err(e)) if restore.is_none_or(|r| r.0 != Status::Failed) => ui::notice(ui, P.bad, &t.t("drvx.error").replace("{error}", e)),
            Some(Ok(o)) => {
                if o.done + o.failed > 0 {
                    ui::notice(ui, if o.failed == 0 { P.ok } else { P.bad }, t.t(if o.failed == 0 { "drvx.done.ok" } else { "drvx.done.partial" }));
                }
                if o.opened > 0 {
                    ui::notice(ui, P.warn, t.tx("Falta uma parte: termine na janela da AMD, que ficou aberta. O driver só muda depois disso.", "One part is left: finish in AMD's window, which is open. The driver only changes after that."));
                }
                if o.via_catalog > 0 {
                    ui::help(ui, &t.t("drvx.done.viaCatalog").replace("{n}", &o.via_catalog.to_string()));
                }
                if o.reboot {
                    ui::notice(ui, P.warn, t.t("drvx.done.reboot"));
                }
                if o.missing > 0 {
                    ui::notice(ui, P.warn, &t.t("drvx.done.stillMissing").replace("{n}", &o.missing.to_string()));
                }
            }
            _ => {}
        }
        if !log.is_empty() {
            dh_core::ui::fold(t.t("drvx.log")).id_salt("driver log").show(ui, |ui| {
                if ui::button(ui, t.tx("Copiar", "Copy"), true).clicked() {
                    ui.ctx().copy_text(log.clone());
                }
                ui.add(egui::Label::new(RichText::new(&log).font(theme::mono(11.5)).color(P.muted)).wrap());
            });
        }
    }

    fn cards(&self, ui: &mut Ui, t: &I18n) {
        let Some(data) = &self.data else { return };
        ui::section(ui, t.t("driver.adapters"));
        let list: Vec<&Device> = data.devices.iter().filter(|d| d.display).collect();
        if list.is_empty() {
            ui::help(ui, t.t("driver.none"));
        }
        for d in list {
            ui::card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&d.name).font(theme::medium(13.5)).color(P.strong)).on_hover_text(&d.id);
                    if let Some(v) = d.gpu {
                        ui.label(dim(v.name()));
                    }
                    if d.reason.is_some() {
                        ui.label(RichText::new(why(t, d)).size(11.5).color(P.warn));
                    }
                });
                let or = |s: &str| if s.is_empty() { "--".to_string() } else { s.to_string() };
                let version = match (d.gpu, super::plan::nvidia_version(&d.version)) {
                    (Some(Vendor::Nvidia), v) if !v.is_empty() && !d.needs() => format!("{v} ({})", d.version),
                    _ => or(&d.version),
                };
                let mut rows = vec![(t.t("driver.col.version").to_string(), version), (t.t("driver.col.date").into(), or(&d.date)), (t.t("driver.col.provider").into(), or(&d.provider))];
                if let Some(b) = board_partner(&d.id) {
                    rows.push((t.t("driver.col.boardPartner").into(), b.into()));
                }
                rows.push((t.t("driver.col.vram").into(), if d.vram > 0 { t.bytes(d.vram as f64) } else { "--".into() }));
                ui::facts(ui, &d.id, &rows);
                match d.gpu {
                    Some(v) => {
                        ui.horizontal_wrapped(|ui| {
                            for (k, url) in ["driver.official.autoDetect", "driver.official.app", "driver.official.manual"].iter().zip(v.pages()) {
                                if ui::button(ui, t.t(k), true).clicked() {
                                    dh_core::sys::open_url(url);
                                }
                            }
                        });
                    }
                    None => {
                        ui::help(ui, t.t("driver.official.none"));
                    }
                }
            });
        }
    }

    fn camera(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        if self.camera.is_none() && !self.camera_read.running() {
            self.camera_read.start(&ctx, camera::read);
        }
        if let Some(r) = self.camera_read.poll() {
            self.camera = Some(r.unwrap_or_default());
        }
        if let Some(r) = self.camera_work.poll() {
            self.camera_said = Some(r.unwrap_or(Err("--".into())));
            self.camera_read.start(&ctx, camera::read);
        }
        ui::section(ui, t.t("driver.camera.title"));
        ui::help(ui, t.t("driver.camera.subtitle"));
        let Some(s) = self.camera.clone() else {
            dh_core::ui::spinner(ui);
            return;
        };
        ui::card(ui, |ui| {
            for (n, c) in &s.cameras {
                ui.horizontal(|ui| {
                    ui::icon(ui, "Camera", 15.0, P.soft);
                    ui.label(n);
                    ui.label(if *c == 0 { RichText::new("OK").size(11.5).color(P.ok) } else { RichText::new(format!("{c}")).size(11.5).color(P.warn) });
                });
            }
            for i in &s.issues {
                ui.add(egui::Label::new(RichText::new(problem(t, i)).color(P.warn)).wrap());
            }
            if s.issues.is_empty() {
                ui.label(RichText::new(t.t("driver.camera.ok")).color(P.ok));
            }
            let busy = self.camera_work.running() || self.camera_read.running();
            match &self.camera_said {
                _ if busy => {} // the new look at the camera decides what to say
                Some(Ok(())) if self.camera_undone => ui::notice(ui, P.ok, t.tx("O reparo foi desfeito.", "The repair was undone.")),
                Some(Ok(())) if s.issues.iter().any(|i| *i != Issue::NoCamera) => ui::notice(ui, P.warn, t.tx("O reparo terminou, mas ainda falta resolver o que aparece acima.", "The repair finished, but what is shown above still has to be solved.")),
                Some(Ok(())) => ui::notice(ui, P.ok, t.tx("Pronto. Reconecte a câmera se ela ainda não aparecer.", "Done. Reconnect the camera if it still does not show up.")),
                Some(Err(e)) => ui::notice(ui, P.bad, &match e.strip_prefix("DarkOS: ") {
                    Some(e) => t.tx("O resto do reparo foi feito, mas os itens do DarkOS não voltaram: {e}", "The rest of the repair was done, but the DarkOS items did not come back: {e}").replace("{e}", e),
                    None => e.clone(),
                }),
                None => {}
            }
            if s.darkos {
                ui::help(ui, t.tx("No DarkOS, o reparo também desfaz os itens do catálogo que desligam a captura de tela e os apps em segundo plano. Para aplicá-los de novo, use a tela DarkOS.", "On DarkOS, the repair also takes back the catalogue items that switch off screen capture and background apps. To apply them again, use the DarkOS page."));
            }
            let admin = dh_core::sys::elevated();
            let fixable = s.darkos || s.issues.iter().any(Issue::fixable);
            if fixable || s.repaired {
                ui::admin_gate(ui, t, "driver");
            }
            ui.horizontal_wrapped(|ui| {
                if ui::button(ui, t.t("driver.camera.check"), !busy).clicked() {
                    self.camera_said = None;
                    self.camera_read.start(&ctx, camera::read);
                }
                if ui::button(ui, t.t(if self.camera_work.running() { "driver.camera.repairing" } else { "driver.camera.repair" }), admin && !busy && fixable).clicked() {
                    self.camera_undone = false;
                    self.camera_work.start(&ctx, || {
                        let _busy = Busy::new("o reparo da câmera", "the camera repair");
                        camera::repair()
                    });
                }
                if s.issues.iter().any(Issue::needs_driver) && ui::button(ui, t.tx("Procurar o driver", "Look for the driver"), !self.search.running() && !self.work.running()).clicked() {
                    self.to_top = true;
                    self.look(&ctx, self.unlocked);
                }
                if s.repaired && ui::button(ui, t.tx("Desfazer o reparo", "Undo the repair"), admin && !busy).clicked() {
                    self.camera_undone = true;
                    self.camera_work.start(&ctx, camera::undo);
                }
            });
        });
    }
}

impl dh_core::Page for Page {
    /// DarkHub closed halfway last time: Windows Update goes back to how it was, without waiting for this page.
    fn start(&mut self, ctx: &egui::Context) {
        self.left_on = left_on();
        if self.left_on && dh_core::sys::elevated() {
            self.relock.start(ctx, || {
                let _ = lock(); // what fails stays in the file, and the page says so
            });
        }
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let ctx = ui.ctx().clone();
        if std::mem::take(&mut self.to_top) {
            ui.scroll_to_cursor(Some(egui::Align::TOP));
        }
        ui::title(ui, t.t("driver.title"), t.t("drvx.pageSubtitle"));
        if self.data.is_none() && !self.failed && !self.search.running() {
            self.look(&ctx, false);
        }
        if self.relock.poll().is_some() {
            self.left_on = left_on();
        }
        if let Some(r) = self.search.poll() {
            self.left_on = left_on();
            match r {
                Ok(s) => {
                    self.picked = s.items.iter().filter(|i| i.recommended).map(|i| i.id.clone()).collect();
                    self.data = Some(Arc::new(s));
                }
                Err(()) => self.failed = true,
            }
        }
        if let Some(r) = self.work.poll() {
            self.left_on = left_on();
            let r = r.unwrap_or(Err("--".into()));
            if r.is_ok() {
                self.search.start(&ctx, search(self.unlocked)); // what is still missing now
            }
            self.outcome = Some(r);
        }
        if self.left_on && !self.search.running() && !self.work.running() && !self.relock.running() {
            ui::notice(ui, P.warn, t.tx("O Windows Update continua ligado desde a última busca ou instalação do DarkHub, porque não deu para desligá-lo de volta. O DarkHub tenta de novo ao abrir como administrador e a cada nova busca.", "Windows Update is still on since DarkHub's last search or installation, because it could not be turned back off. DarkHub tries again when it opens as administrator and at each new search."));
            ui::admin_gate(ui, t, "driver");
        }
        if self.data.as_ref().is_some_and(|d| d.reboot) {
            ui::notice(ui, P.warn, t.t("driver.rebootPending"));
        }
        self.missing(ui, t);
        self.result(ui, t);
        ui::help(ui, t.t("drvx.handoffNote"));
        ui.add_space(12.0);
        self.cards(ui, t);
        ui.add_space(12.0);
        self.camera(ui, t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::plan::{Found, plan, tests::card};
    use crate::testkit::{screen, wait};
    use dh_core::i18n::Lang;
    use egui_kittest::kittest::Queryable;
    #[test]
    fn plan_on_screen() {
        let gpu = Device::new(card("10DE", "2D05", "BasicDisplay", "Microsoft Basic Display Adapter"));
        let found = vec![Found { id: "a".into(), title: "NVIDIA - Display".into(), version: "32.0".into(), date: "2026-01-02".into(), size: 5 << 20, fixes: vec![gpu.id.clone()], ..Default::default() }];
        let devices = vec![gpu];
        for lang in [Lang::Pt, Lang::En] {
            let s = Search { items: plan(&devices, &[], &[], &found), devices: devices.clone(), wu: Wu::Blocked(vec![Blocker::Service]), catalog_error: Some("timeout".into()), maker_errors: vec![(Vendor::Nvidia, "x".into()), (Vendor::Nvidia, format!("GTX 770: {NO_NEWER}"))], intel: Some("https://x"), reboot: true, restore: Some(crate::driver::Point { number: 7, at: 0 }), updates: vec![], packages: vec![], found: found.clone(), build: 26100, arch: "AMD64".into() };
            let mut h = screen(Page { data: Some(Arc::new(s)), camera: Some(camera::State { cameras: vec![("Cam".into(), 10)], issues: vec![Issue::Device("Cam".into(), 10), Issue::Denied], repaired: true, darkos: true }), ..Default::default() }, lang);
            h.state().live.lock().unwrap().items.insert("cat:a".into(), (Status::Failed, "80004002".into()));
            wait(&mut h, "NVIDIA - Display");
            let pt = lang == Lang::Pt;
            for text in ["80004002", if pt { "não tem mais driver novo" } else { "no newer driver" }, if pt { "nº 7" } else { "#7" }, if pt { "Procurar o driver" } else { "Look for the driver" }] {
                assert!(h.query_all_by_label_contains(text).next().is_some(), "{text}");
            }
            // AMD's window is open: nothing is finished yet
            h.state_mut().outcome = Some(Ok(Outcome { opened: 1, ..Default::default() }));
            h.run_steps(3);
            assert!(h.query_all_by_label_contains(if pt { "termine na janela da AMD" } else { "finish in AMD's window" }).next().is_some());
            assert!(h.query_all_by_label_contains(if pt { "Instalação concluída" } else { "Install finished" }).next().is_none());
            h.state_mut().asking = Some(vec!["cat:a".into()]);
            h.run_steps(3);
            assert!(!h.state().work.running());
        }
    }
}
