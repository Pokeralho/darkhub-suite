//! "Camera": what a camera needs to work, point by point, and one button that puts it right.
use super::*;
use crate::driver::camera::{self, Issue, State};
use dh_core::theme;
use eframe::egui::{Align, Layout, RichText, Sense, UiBuilder, vec2};

#[derive(Default)]
pub(super) struct Camera {
    state: Option<State>,
    read: Job<State>,
    /// The reading died: no answer is not "all is well".
    broken: bool,
}
impl Camera {
    /// After a repair, or because the person asks.
    pub fn again(&mut self, ctx: &egui::Context) {
        if !self.read.running() {
            self.broken = false;
            self.read.start(ctx, camera::read);
        }
    }
    #[cfg(test)]
    pub fn with(state: State) -> Self {
        Self { state: Some(state), ..Default::default() }
    }
}

/// The points of the list: icon and name.
fn points(t: &I18n) -> [(&'static str, &'static str); 6] {
    [
        ("Camera", t.tx("Câmera", "Camera")),
        ("Settings2", t.tx("Serviços do Windows", "Windows services")),
        ("Lock", t.tx("Permissão dos aplicativos", "App permission")),
        ("Shield", t.tx("Políticas do Windows", "Windows policies")),
        ("AppWindow", t.tx("Captura de tela", "Screen capture")),
        ("Usb", t.tx("Portas USB", "USB ports")),
    ]
}
fn point(i: &Issue) -> usize {
    match i {
        Issue::Device(..) | Issue::NoDriver(_) => 0,
        Issue::Service(s) if s.starts_with("CaptureService") || s.starts_with("DevicesFlow") => 4,
        Issue::Service(_) => 1,
        Issue::Denied | Issue::DeniedDesktop => 2,
        Issue::Policy | Issue::CameraOff => 3,
        Issue::CapturePolicy | Issue::SnippingTool => 4,
        Issue::Usb(_) => 5,
    }
}
/// Where these were, each point once and in the order of the list.
pub(super) fn names(t: &I18n, l: &[Issue]) -> String {
    let at: Vec<usize> = l.iter().map(point).collect();
    points(t).iter().enumerate().filter(|(n, _)| at.contains(n)).map(|(_, p)| p.1).collect::<Vec<_>>().join(" · ")
}
fn problem(t: &I18n, i: &Issue) -> String {
    match i {
        Issue::Device(n, 22) => format!("{n}: {}", t.tx("desligada no Gerenciador de Dispositivos", "turned off in the Device Manager")),
        Issue::Device(n, c) => format!("{n}: {}", t.tx("driver ausente ou com erro (código {c})", "driver missing or failing (code {c})").replace("{c}", &c.to_string())),
        Issue::NoDriver(n) => format!("{n}: {}", t.tx("sem driver", "no driver")),
        Issue::Service(n) => t.tx("{n} desativado", "{n} is disabled").replace("{n}", n.split('_').next().unwrap_or(n)),
        Issue::Denied => t.tx("Acesso à câmera negado na privacidade", "Camera access denied in the privacy settings").into(),
        Issue::DeniedDesktop => t.tx("Navegadores e Discord sem permissão", "Browsers and Discord are not allowed").into(),
        Issue::Policy => t.tx("Uma política bloqueia os aplicativos", "A policy blocks the apps").into(),
        Issue::CameraOff => t.tx("Uma política desliga a câmera", "A policy turns the camera off").into(),
        Issue::CapturePolicy => t.tx("Bloqueada por uma política", "Blocked by a policy").into(),
        Issue::SnippingTool => t.tx("Desligada por uma política", "Turned off by a policy").into(),
        Issue::Usb(n) => count(*n, t.tx("1 aparelho USB com falha: reconecte a câmera depois", "1 USB device failing: reconnect the camera afterwards"), t.tx("aparelhos USB com falha: reconecte a câmera depois", "USB devices failing: reconnect the camera afterwards")),
    }
}

impl Page {
    pub(super) fn camera(&mut self, ui: &mut Ui, t: &I18n) -> Option<Act> {
        let ctx = ui.ctx().clone();
        match self.camera.read.poll() {
            Some(Ok(s)) => self.camera.state = Some(s),
            Some(Err(())) => (self.camera.state, self.camera.broken) = (None, true),
            None => {}
        }
        if self.camera.broken {
            ui::empty(ui, "Camera", t.tx("Não deu para conferir a câmera", "The camera could not be checked"), "", |ui| {
                if ui::act(ui, "RefreshCw", t.tx("Verificar", "Check"), !self.busy()).clicked() {
                    self.camera.again(&ctx);
                }
            });
            return None;
        }
        if self.camera.state.is_none() {
            self.camera.again(&ctx);
        }
        self.said(ui, t, Tab::Camera);
        let mut todo = None;
        let Some(s) = self.camera.state.clone() else {
            ui::skeleton(ui, vec2(ui.available_width(), 104.0));
            ui.add_space(4.0);
            ui::grid(ui, 280.0, points(t).len(), |ui, _| {
                ui::skeleton(ui, vec2(ui.available_width(), 72.0));
            });
            return None;
        };
        let free = !self.busy() && !self.camera.read.running();
        let fixable = s.issues.iter().any(Issue::fixable);
        let tint = ui::here(&ctx).tint;
        ui::card(ui, |ui| head(ui, 64.0, |ui| {
            ui::at_right(ui, |ui| {
                if fixable || (s.darkos && !s.issues.is_empty()) {
                    if ui::go(ui, "Wrench", t.tx("Reparar", "Repair"), free).clicked() {
                        todo = Some(Act::Change(Busy::new("o reparo da câmera", "the camera repair"), Box::new(|| camera::repair().map(Did::Camera))));
                    }
                } else if s.issues.iter().any(Issue::needs_driver) && ui::go(ui, "Search", t.tx("Procurar o driver", "Look for the driver"), free).clicked() {
                    todo = Some(Act::Tab(Tab::Updates));
                }
                if ui::act(ui, "RefreshCw", t.tx("Verificar", "Check"), free).clicked() {
                    self.camera.again(&ctx);
                }
                if s.repaired && ui::act(ui, "Undo2", t.tx("Desfazer o reparo", "Undo the repair"), free).clicked() {
                    todo = Some(Act::Change(Busy::new("desfazer o reparo da câmera", "undoing the camera repair"), Box::new(|| camera::undo().map(|()| Did::CameraBack))));
                }
            });
            ui::glyph(ui, "Camera", tint, 64.0);
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.add_space(9.0);
                let title = match (s.issues.len(), s.cameras.len()) {
                    (0, 0) => t.tx("Nenhuma câmera ligada neste PC", "No camera is connected to this PC").to_string(),
                    (0, _) => t.tx("A câmera está pronta", "The camera is ready").to_string(),
                    (n, _) => count(n, t.tx("1 coisa impede a câmera ou a captura de tela", "1 thing stops the camera or the screen capture"), t.tx("coisas impedem a câmera ou a captura de tela", "things stop the camera or the screen capture")),
                };
                ui.label(RichText::new(title).font(theme::semibold(17.0)).color(P.strong));
                let text = if s.issues.is_empty() && s.cameras.is_empty() { t.tx("O caminho está livre: ligue uma câmera e ela deve funcionar.", "The way is clear: connect a camera and it should work.") } else { t.tx("Para quando ela não aparece no navegador, no Discord ou no Teams, ou o print não funciona.", "For when it does not show up in the browser, Discord or Teams, or screenshots do not work.") };
                ui.add(egui::Label::new(RichText::new(text).size(13.0).color(P.muted)).wrap());
            });
        }));
        ui.add_space(6.0);
        let points = points(t);
        ui::grid(ui, 280.0, points.len(), |ui, n| {
            let bad: Vec<String> = s.issues.iter().filter(|i| point(i) == n).map(|i| problem(t, i)).collect();
            let names: Vec<&str> = s.cameras.iter().map(|c| c.0.as_str()).collect();
            let (icon, name) = points[n];
            let (text, state) = if !bad.is_empty() {
                (bad.join(". "), Some(("AlertTriangle", P.warn)))
            } else if n == 0 && names.is_empty() {
                (t.tx("Nenhuma encontrada", "None found").into(), None)
            } else {
                (if n == 0 { names.join(", ") } else { t.tx("Sem bloqueio", "Nothing in the way").into() }, Some(("CheckCircle2", P.ok)))
            };
            check(ui, icon, tint, name, &text, state);
        });
        if s.darkos && !s.issues.is_empty() {
            ui.add_space(6.0);
            ui::help(ui, t.tx("No DarkOS, o reparo também desfaz os itens que desligam a captura de tela e os aplicativos em segundo plano. Para aplicá-los de novo, use a tela DarkOS.", "On DarkOS, the repair also takes back the items that switch off screen capture and background apps. To apply them again, use the DarkOS page."));
        }
        todo
    }
}

/// One point: what it is, how it is, and the mark of its state.
fn check(ui: &mut Ui, icon: &'static str, tint: Color32, name: &str, text: &str, state: Option<(&'static str, Color32)>) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 72.0), Sense::hover());
    ui.painter().add(ui::plate(r, P.card, P.line));
    let mut c = ui.new_child(UiBuilder::new().id_salt(name).max_rect(r.shrink2(vec2(14.0, 8.0))).layout(Layout::left_to_right(Align::Center)));
    ui::at_right(&mut c, |ui| if let Some((icon, color)) = state {
        ui::icon(ui, icon, 18.0, color);
    });
    ui::glyph(&mut c, icon, tint, 40.0);
    c.add_space(6.0);
    ui::lines(&mut c, name, text);
}
