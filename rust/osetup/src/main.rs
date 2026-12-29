#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! The installer of DarkOS. In Windows PE it covers the screen, asks where to install and does it; `--welcome`, in the new
//! system, covers the first logon until the desktop is ready. Closed without installing, the setup of Windows goes on.
mod bar;
mod disk;
mod host;
mod install;
mod pc;
mod pick;
mod raster;
mod welcome;

use dh_core::i18n::{I18n, Lang};
use dh_core::theme::{self, P};
use dh_core::tour::Tour;
use dh_core::{eclipse, motion, ui};
use eframe::egui::{self, Align2, FontId, Id, Key, Rect, RichText, Role, Sense, Ui, UiBuilder, WidgetInfo, pos2, vec2};
use install::{Failure, Phase, Progress, Work};
use pick::{Pick, Wish};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const VERSION: &str = "1.1";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    #[cfg(debug_assertions)]
    if has("--shot") {
        return shots::shot(&args);
    }
    if has("--welcome") {
        welcome::start(&args);
        return;
    }
    // nothing here is for a Windows in use
    if !in_pe() {
        use windows::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MessageBoxW};
        unsafe { MessageBoxW(None, windows::core::w!("Este programa roda quando o PC inicia pelo pendrive do DarkOS."), windows::core::w!("DarkOS"), MB_ICONINFORMATION) };
        return;
    }
    let mut s = Setup::new(media());
    if let Err(e) = host::run(&mut s) {
        install::log(&format!("window: {e}"));
    }
}
fn in_pe() -> bool {
    use windows::Win32::System::Registry::{HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegOpenKeyExW};
    let mut k = HKEY::default();
    let there = unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, windows::core::w!(r"SYSTEM\CurrentControlSet\Control\MiniNT"), None, KEY_READ, &mut k) }.is_ok();
    if there {
        let _ = unsafe { RegCloseKey(k) };
    }
    there
}
/// The program is in `\DarkOS` of the media.
fn media() -> PathBuf {
    std::env::current_exe().ok().and_then(|e| e.ancestors().last().map(Path::to_path_buf)).unwrap_or_default()
}

/// What happens after the window goes away.
#[derive(Clone, Copy, PartialEq)]
pub enum End {
    Restart,
    Off,
    /// The setup of Windows takes over.
    Windows,
}

enum Step {
    Hello,
    Pick,
    Install,
    Ready,
    Failed(Failure),
}

pub struct Setup {
    t: I18n,
    step: Step,
    media: PathBuf,
    bios: bool,
    pick: Pick,
    progress: Arc<Progress>,
    installing: ui::Job<Result<(), Failure>>,
    looking: ui::Job<Vec<disk::Disk>>,
    driving: ui::Job<usize>,
    /// Folders with drivers that were loaded.
    drivers: Vec<PathBuf>,
    browsing: Option<PathBuf>,
    found: Option<usize>,
    tour: Tour,
    /// When `Ready` came, by the clock of the window.
    ready: f64,
    end: End,
    /// Fading to black since then.
    leaving: Option<f64>,
    gone: bool,
    gone_down: bool,
}

const READY: f64 = 10.0;

impl Setup {
    pub fn new(media: PathBuf) -> Self {
        Self { t: I18n::new(Lang::Pt), step: Step::Hello, media, bios: !pc::uefi(), pick: Pick::default(), progress: Default::default(), installing: Default::default(), looking: Default::default(), driving: Default::default(), drivers: vec![], browsing: None, found: None, tour: Default::default(), ready: 0.0, end: End::Windows, leaving: None, gone: false, gone_down: false }
    }

    fn look(&mut self, ctx: &egui::Context) {
        let letter = self.media.to_string_lossy().chars().next().unwrap_or('X');
        self.looking.start(ctx, move || pc::disks(pc::disk_of(letter)));
    }
    fn leave(&mut self, ctx: &egui::Context, end: End) {
        if self.leaving.is_none() {
            self.end = end;
            self.leaving = Some(ctx.input(|i| i.time));
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(r) = self.looking.poll() {
            self.pick.set(r.unwrap_or_default(), self.bios);
        }
        if let Some(r) = self.driving.poll() {
            let n = r.unwrap_or(0);
            if n > 0 && let Some(d) = self.browsing.take() {
                self.drivers.push(d);
            }
            self.found = Some(n);
            self.look(ctx);
        }
        if let Some(r) = self.installing.poll() {
            self.step = match r.unwrap_or_else(|()| Err(Failure { text: "O instalador parou de responder.".into(), touched: true })) {
                Ok(()) => {
                    self.ready = ctx.input(|i| i.time);
                    Step::Ready
                }
                Err(f) => {
                    install::log(&f.text);
                    Step::Failed(f)
                }
            };
        }
        if ctx.input(|i| i.key_pressed(Key::F10) && i.modifiers.shift) {
            // as in the setup of Windows
            let _ = std::process::Command::new("cmd.exe").current_dir("X:\\").spawn();
            host::step_back();
        }
    }

    fn begin(&mut self, ctx: &egui::Context) {
        let Some((disk, layout)) = self.pick.chosen() else { return };
        self.progress = Default::default();
        self.step = Step::Install;
        let (p, w) = (self.progress.clone(), Work { disk, layout, drivers: self.drivers.clone(), media: self.media.clone() });
        self.installing.start(ctx, move || install::install(&w, &p));
    }

    /// A line of controls in the middle.
    fn row(&mut self, ui: &mut Ui, r: Rect, y: f32, add: impl FnOnce(&mut Self, &mut Ui)) {
        let mut row = ui.new_child(UiBuilder::new().id_salt(("row", y as i32)).max_rect(Rect::from_min_size(pos2(r.left(), y), vec2(r.width(), 40.0))));
        ui::middle(&mut row, |ui| add(self, ui));
    }

    fn scene(&mut self, ui: &mut Ui, r: Rect) {
        let ctx = ui.ctx().clone();
        let id = |s: &str| Id::unique(("darkos", s));
        let (busy, ready) = (matches!(self.step, Step::Install), matches!(self.step, Step::Ready));
        let turn = motion::to(&ctx, id("turn"), if busy { self.progress.all() } else { f32::from(u8::from(ready)) }, 0.5);
        let woke = motion::on(&ctx, id("woke"), ready, 0.7);
        let (eye, y) = eclipse::stage_at_work(ui, r, turn, motion::grow(&ctx, id("open"), 1.4), woke, busy);
        let seen = motion::on(&ctx, id("count"), busy, motion::SLOW);
        if seen > 0.0 {
            let text = format!("{:.0}%", turn * 100.0);
            ui.painter().text(eye.center(), Align2::CENTER_CENTER, &text, theme::display(eye.height() * 0.24), P.strong.gamma_multiply(seen));
            ui.interact(eye, id("eye"), Sense::hover()).widget_info(|| WidgetInfo::labeled(Role::ProgressIndicator, true, &text));
        }
        let name = match self.step {
            Step::Hello => "hello",
            Step::Install => "install",
            Step::Ready => "ready",
            Step::Failed(_) => "failed",
            Step::Pick => "pick",
        };
        let e = motion::enter(&ctx, id(name), 0.5);
        motion::arriving(ui, e, 12.0, |ui| match self.step {
            Step::Hello => self.hello(ui, r, y),
            Step::Install => self.working(ui, r, y),
            Step::Ready => self.finished(ui, r, y),
            Step::Failed(_) => self.failed(ui, r, y),
            Step::Pick => {}
        });
    }

    fn hello(&mut self, ui: &mut Ui, r: Rect, y: f32) {
        let ok = pc::processor_is_enough();
        let line = if ok { "O Windows 11 pronto para jogar, com o DarkHub já instalado. Nada muda neste PC até você escolher o disco e confirmar." } else { "O processador deste PC não tem as instruções SSE4.2 e POPCNT. Nenhum Windows 11 atual inicia nele, e o DarkOS também não. Nada foi alterado." };
        let y = eclipse::words(ui, r, y, if ok { "DarkOS" } else { "Este PC não roda o DarkOS" }, line);
        self.row(ui, r, y + 34.0, |s, ui| {
            if ok && ui::go(ui, "ArrowRight", "Começar", true).clicked() {
                s.step = Step::Pick;
                s.look(ui.ctx());
            }
            if ui::act(ui, "Power", "Desligar", true).clicked() {
                s.leave(ui.ctx(), End::Off);
            }
        });
        let memory = pc::memory();
        let facts = format!("Versão {VERSION}  ·  {}{}", if memory > 0 { format!("{} de memória  ·  ", self.t.bytes(memory as f64)) } else { String::new() }, if self.bios { "BIOS" } else { "UEFI" });
        ui.painter().text(pos2(r.center().x, r.bottom() - 66.0), Align2::CENTER_CENTER, facts, theme::mono(11.0), P.muted);
        self.row(ui, r, r.bottom() - 52.0, |s, ui| if ui::more(ui, "Usar o instalador do Windows").on_hover_text("Fecha esta tela e segue com o instalador original.").clicked() {
            s.leave(ui.ctx(), End::Windows);
        });
    }

    fn working(&mut self, ui: &mut Ui, r: Rect, y: f32) {
        let line = match self.progress.phase() {
            Phase::Disk => "Preparando o disco",
            Phase::Check => "Conferindo os arquivos da instalação",
            Phase::Copy => "Copiando o sistema. Esta é a parte mais demorada.",
            Phase::Drivers => "Colocando os drivers",
            Phase::Boot => "Gravando a inicialização",
            Phase::Finish => "Preparando a primeira entrada",
        };
        let y = eclipse::words(ui, r, y, "Instalando", line);
        let t = self.t.clone();
        self.tour.show(ui, &t, r, y + 28.0);
        ui.painter().text(pos2(r.center().x, r.bottom() - 40.0), Align2::CENTER_CENTER, "Não desligue o PC nem tire o pendrive.", FontId::proportional(12.5), P.muted);
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
    }

    fn finished(&mut self, ui: &mut Ui, r: Rect, y: f32) {
        let left = (READY - (ui.input(|i| i.time) - self.ready)).max(0.0);
        let y = eclipse::words(ui, r, y, "Pronto", &format!("O PC reinicia em {:.0} e termina sozinho. Se ele pedir uma tecla para iniciar pelo pendrive, não aperte nada.", left.ceil()));
        self.row(ui, r, y + 30.0, |s, ui| if ui::go(ui, "RefreshCw", "Reiniciar agora", true).clicked() {
            s.leave(ui.ctx(), End::Restart);
        });
        if left <= 0.0 {
            self.leave(ui.ctx(), End::Restart);
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    }

    fn failed(&mut self, ui: &mut Ui, r: Rect, y: f32) {
        let Step::Failed(f) = &self.step else { return };
        let (text, touched) = (f.text.clone(), f.touched);
        let y = eclipse::words(ui, r, y, "Não deu para instalar", &text);
        self.row(ui, r, y + 30.0, |s, ui| {
            if ui::go(ui, "RotateCcw", if touched { "Escolher o disco de novo" } else { "Voltar" }, true).clicked() {
                s.step = Step::Pick;
                s.look(ui.ctx());
            }
            if ui::act(ui, "Power", "Desligar", true).clicked() {
                s.leave(ui.ctx(), End::Off);
            }
        });
        self.row(ui, r, y + 78.0, |s, ui| if ui::more(ui, "Usar o instalador do Windows").clicked() {
            s.leave(ui.ctx(), End::Windows);
        });
        ui.painter().text(pos2(r.center().x, r.bottom() - 40.0), Align2::CENTER_CENTER, format!("Registro: {}", install::log_file().display()), theme::mono(11.0), P.muted);
    }

    /// Where the drivers are: folders of the other drives, one level at a time.
    fn browse(&mut self, ctx: &egui::Context) {
        let Some(at) = self.browsing.clone() else { return };
        let here = at.as_os_str().is_empty();
        let mut dirs: Vec<PathBuf> = if here { ('A'..='Z').map(|c| PathBuf::from(format!("{c}:\\"))).filter(|p| !p.starts_with("X:\\") && p.exists()).collect() } else { std::fs::read_dir(&at).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect() };
        dirs.sort();
        let (busy, mut go, mut close) = (self.driving.running(), None, false);
        let m = ui::modal(ctx, Id::unique("drivers")).show(ctx, |ui| {
            ui.set_width(560.0);
            ui::title(ui, "Carregar driver", "Para um disco que não aparece. Baixe o driver de armazenamento (Intel RST ou VMD, por exemplo) no site do fabricante, extraia num pendrive e abra a pasta dele aqui.");
            ui.horizontal(|ui| {
                if !here && ui::icon_button(ui, "ArrowLeft", "Voltar").clicked() {
                    go = Some(at.parent().map(Path::to_path_buf).unwrap_or_default());
                }
                ui.label(RichText::new(if here { "Este PC".into() } else { at.display().to_string() }).font(theme::mono(12.0)).color(P.soft));
            });
            egui::ScrollArea::vertical().max_height(260.0).min_scrolled_height(260.0).auto_shrink([false, false]).show(ui, |ui| {
                for d in &dirs {
                    let name = d.file_name().map_or_else(|| d.display().to_string(), |n| n.to_string_lossy().into_owned());
                    let r = ui::row(ui, d, &name, false, 34.0, |ui| {
                        ui.add_space(8.0);
                        ui::icon(ui, if here { "HardDrive" } else { "Folder" }, 15.0, P.muted);
                        ui.label(&name);
                    });
                    if r.clicked() {
                        go = Some(d.clone());
                    }
                }
                if dirs.is_empty() {
                    ui::help(ui, "Não há outras pastas aqui.");
                }
            });
            if let Some(n) = self.found {
                ui::notice(ui, if n > 0 { P.ok } else { P.warn }, &if n > 0 { format!("{n} carregado(s). A lista de discos foi atualizada.") } else { "Nenhum driver desta pasta serve neste PC.".into() });
            }
            ui.horizontal(|ui| {
                if ui::go(ui, "Download", "Carregar desta pasta", !here && !busy).clicked() {
                    self.found = None;
                    let d = at.clone();
                    self.driving.start(ctx, move || install::load_driver(&d));
                }
                if busy {
                    ui::spinner(ui);
                }
                close = ui::button(ui, "Fechar", !busy).clicked();
            });
        });
        if let Some(p) = go.filter(|_| !busy) {
            self.found = None;
            self.browsing = Some(p);
        }
        if (close || m.should_close()) && !busy {
            self.browsing = None;
        }
    }
}

impl host::App for Setup {
    fn done(&self) -> bool {
        self.gone
    }
    fn works(&self) -> bool {
        matches!(self.step, Step::Install)
    }
    fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ui::set_words(&ctx, &self.t);
        self.poll(&ctx);
        let r = ctx.content_rect();
        ui.painter().rect_filled(r, 0.0, P.bg);
        if matches!(self.step, Step::Pick) {
            let e = motion::enter(&ctx, Id::unique("pick-in"), 0.45);
            let wish = motion::arriving(ui, e, 14.0, |ui| self.pick.show(ui, &self.t, r, self.looking.running()));
            match wish {
                Some(Wish::Back) => self.step = Step::Hello,
                Some(Wish::Again) => self.look(&ctx),
                Some(Wish::Driver) => {
                    self.found = None;
                    self.browsing = Some(PathBuf::new());
                }
                Some(Wish::Install) => self.begin(&ctx),
                None => {}
            }
            self.browse(&ctx);
        } else {
            self.scene(ui, r);
        }
        if let Some(from) = self.leaving {
            let k = ((ctx.input(|i| i.time) - from) / 0.9).min(1.0) as f32;
            ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("fade"))).rect_filled(r, 0.0, egui::Color32::BLACK.gamma_multiply(k * k * (3.0 - 2.0 * k)));
            if k < 1.0 {
                ctx.request_repaint();
            } else if self.end == End::Windows {
                self.gone = true;
            } else if !self.gone_down {
                // the window stays, black, until Windows PE takes it down: behind it there is a purple screen
                self.gone_down = true;
                let off = self.end == End::Off;
                std::thread::spawn(move || install::restart(off));
            }
        }
    }
}

/// `--shot <scene> <file.png> [1920x1080]`: paints one scene without a window and without touching this PC.
#[cfg(debug_assertions)]
mod shots {
    use super::*;
    use crate::disk::{Disk, GB, Kind, MB, Part};

    fn disks() -> Vec<Disk> {
        let p = |n, at, size, kind, label: &str, used: u64, windows| Part { n, at, size, kind, fs: if kind == Kind::Data { "NTFS".into() } else { String::new() }, label: label.into(), used: (kind == Kind::Data).then_some(used), windows, locked: false, floor: 0 };
        let a = MB + 100 * MB + 16 * MB;
        vec![
            Disk { n: 0, name: "KINGSTON SNV3S1000G".into(), serial: "A".into(), size: 931 * GB, gpt: Some(true), usb: false, parts: vec![p(1, MB, 100 * MB, Kind::Efi, "", 0, false), p(2, 101 * MB, 16 * MB, Kind::Msr, "", 0, false), p(3, a, 460 * GB, Kind::Data, "Windows", 180 * GB, true), p(4, a + 460 * GB, 700 * MB, Kind::Recovery, "", 0, false), p(5, a + 461 * GB, 300 * GB, Kind::Data, "Jogos", 210 * GB, false)] },
            Disk { n: 1, name: "ST1000DM010".into(), serial: "B".into(), size: 932 * GB, gpt: Some(false), usb: false, parts: vec![p(1, MB, 931 * GB, Kind::Data, "Fotos", 700 * GB, false)] },
            Disk { n: 2, name: "SanDisk Ultra".into(), serial: "C".into(), size: 58 * GB, gpt: None, usb: true, parts: vec![] },
        ]
    }

    pub fn shot(args: &[String]) {
        let at = args.iter().position(|a| a == "--shot").unwrap_or(0);
        let (scene, file) = (args[at + 1].as_str(), &args[at + 2]);
        let (w, h) = args.get(at + 3).and_then(|s| s.split_once('x')).map_or((1920, 1080), |(w, h)| (w.parse().unwrap_or(1920), h.parse().unwrap_or(1080)));
        let mut c = raster::Canvas::new(w, h);
        let ctx = host::context();
        let mut s = Setup::new("Q:\\".into());
        s.bios = false;
        let mut cover = welcome::Welcome::still();
        match scene {
            "install" => {
                s.progress.set(Phase::Copy, 0.6);
                s.step = Step::Install;
            }
            "ready" => s.step = Step::Ready,
            "failed" => s.step = Step::Failed(Failure { text: "A cópia do sistema parou. O pendrive ou o disco pode estar com defeito. (dism Some(13))".into(), touched: true }),
            _ if scene.starts_with("pick") => {
                s.step = Step::Pick;
                s.pick.set(disks(), false);
                s.pick.demo(scene);
            }
            _ => {}
        }
        let begin = std::time::Instant::now();
        for n in 0..args.get(at + 4).and_then(|s| s.parse().ok()).unwrap_or(130) {
            let app: &mut dyn host::App = if scene == "welcome" { &mut cover } else { &mut s };
            host::pass(&ctx, &mut c, app, vec![], f64::from(n) / 50.0, host::scale_for(h));
        }
        println!("{:.1} ms", begin.elapsed().as_secs_f64() * 1000.0 / 130.0); // of the usual number
        let rgb: Vec<u8> = c.px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
        image::save_buffer(file, &rgb, w as u32, h as u32, image::ColorType::Rgb8).expect("the picture is saved");
    }
}
