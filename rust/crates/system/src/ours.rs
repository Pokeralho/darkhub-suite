//! Other programs of DarkHub that this one recommends. Nothing is downloaded here: the button opens the official page.
use dh_core::i18n::I18n;
use dh_core::theme::P;
use dh_core::ui::{self, Job};
use dh_core::{settings, sys};
use eframe::egui::Ui;
use serde::{Deserialize, Serialize};

pub const RIZETUNE: &str = "https://github.com/Pokeralho/RizeTune/releases/latest";
pub const KALKAN: &str = "https://github.com/Pokeralho/kalkan-rs/releases/latest";

/// Both programs, in Post-install.
pub fn card(ui: &mut Ui, t: &I18n) {
    let open = |ui: &mut Ui, name: &str, url: &str| {
        let r = ui::button(ui, t.tx("Ver no GitHub", "See on GitHub"), true).on_hover_text(url);
        r.ctx.accesskit_node_builder(r.id, |n| n.set_label(format!("{name}: {}", t.tx("ver no GitHub", "see on GitHub"))));
        if r.clicked() {
            sys::open_url(url);
        }
    };
    ui::card(ui, |ui| {
        ui::section(ui, t.tx("Também do DarkHub", "Also from DarkHub"));
        crate::row(ui, "RizeTune", t.tx("Player das músicas do seu PC, grátis e sem anúncios. Baixe a edição Local (RizeTune-Local ... setup.exe); a outra precisa de um servidor seu.", "Player for the music on your PC, free and without ads. Get the Local edition (RizeTune-Local ... setup.exe); the other one needs a server of yours."), |ui| open(ui, "RizeTune", RIZETUNE));
        ui.add_space(6.0);
        crate::row(ui, "Kalkan-RS", t.tx("Só para quem tem o water cooler Kalkan Aura LCD 240: troca o programa oficial do display por um mais leve, com editor de temas.", "Only for the Kalkan Aura LCD 240 water cooler: replaces the official display program with a lighter one, with a theme editor."), |ui| open(ui, "Kalkan-RS", KALKAN));
    });
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Tips {
    /// The user does not want to see it again.
    kalkan: bool,
}

/// The display of the cooler is plugged in, and Kalkan-RS is not running.
fn wanted() -> bool {
    !settings::load::<Tips>("tips").kalkan && plugged(r"USB\VID_1B80&PID_B550") && !crate::memory::processes().processes().values().any(|p| p.name().eq_ignore_ascii_case("kalkan-rs.exe"))
}
fn plugged(id: &str) -> bool {
    use windows::Win32::Devices::DeviceAndDriverInstallation::*;
    let (mut n, flags) = (0, CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT);
    let r = unsafe { CM_Get_Device_ID_List_SizeW(&mut n, &windows::core::HSTRING::from(id), flags) };
    r == CR_SUCCESS && n > 1 // an empty list is one zero
}

/// The recommendation on the dashboard: only on a PC with the cooler, until dismissed.
#[derive(Default)]
pub struct Tip {
    job: Job<bool>,
    show: Option<bool>,
}
impl Tip {
    pub fn show(&mut self, ui: &mut Ui, t: &I18n) {
        if self.show.is_none() && !self.job.running() {
            self.job.start(ui.ctx(), wanted);
        }
        if let Some(r) = self.job.poll() {
            self.show = Some(r.unwrap_or(false));
        }
        if self.show != Some(true) {
            return;
        }
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui::icon(ui, "Monitor", 16.0, P.corona);
                crate::row(ui, t.tx("O display do seu water cooler tem um programa mais leve", "Your water cooler display has a lighter program"), t.tx("Kalkan-RS, também do DarkHub: temas, letras de música e sensores no Kalkan Aura LCD 240.", "Kalkan-RS, also from DarkHub: themes, song lyrics and sensors on the Kalkan Aura LCD 240."), |ui| {
                    if ui::button(ui, t.tx("Não mostrar mais", "Do not show again"), true).clicked() {
                        self.show = Some(false);
                        _ = settings::save("tips", &Tips { kalkan: true }); // not saved: it only shows again next time
                    }
                    if ui::button(ui, t.tx("Ver no GitHub", "See on GitHub"), true).clicked() {
                        sys::open_url(KALKAN);
                    }
                });
            });
        });
        ui.add_space(8.0);
    }
}

#[cfg(test)]
mod tests {
    /// Windows accepts the filter: a device that no PC has is not there, and some USB hub or device always is.
    #[test]
    fn devices() {
        assert!(!super::plugged(r"USB\VID_FFFE&PID_FFFE"));
        assert!(super::plugged("ACPI"));
    }
}
