//! The settings page.
use crate::app::{App, take_over};
use crate::{carry, shell, update};
use dh_core::i18n::Lang;
use dh_core::{nav, settings};
use dh_core::theme::P;
use dh_core::ui;
use eframe::egui::{RichText, Ui};

pub const TRANSLATION: &str = "translation.json";

/// Rows of one subject on a card, with a line between them.
fn group(ui: &mut Ui, title: &str, rows: impl FnOnce(&mut Ui)) {
    ui::section(ui, title);
    ui::card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 12.0;
        rows(ui);
    });
    ui.add_space(6.0);
}

impl App {
    pub fn settings_page(&mut self, ui: &mut Ui) {
        let before = self.settings.clone();
        ui::head(ui, &self.t, |ui| {
            if ui::act(ui, "FolderOpen", self.t.tx("Pasta de dados", "Data folder"), true).on_hover_text(settings::data_dir().display().to_string()).clicked() {
                dh_core::sys::open_path(&settings::data_dir());
            }
        });
        self.update_notice(ui);
        if let Some((ok, s)) = &self.notice {
            ui::notice(ui, if *ok { P.ok } else { P.bad }, s);
            ui.add_space(6.0);
        }
        group(ui, self.t.tx("Como o DarkHub abre", "How DarkHub opens"), |ui| self.opening(ui));
        self.background(ui);
        group(ui, self.t.tx("Idioma", "Language"), |ui| self.language(ui));
        group(ui, self.t.tx("Levar para outro PC", "Take to another PC"), |ui| self.carry(ui));
        group(ui, self.t.tx("Sobre", "About"), |ui| {
            let version = format!("DarkHub {}", env!("CARGO_PKG_VERSION"));
            ui::setting(ui, "DarkHubMark", &version, self.t.tx("Ele procura uma versão nova sozinho e avisa.", "It looks for a new version by itself and tells you."), |ui| {
                let busy = self.update.running();
                if ui::act(ui, "RefreshCw", self.t.tx("Procurar agora", "Check now"), !busy).clicked() {
                    self.asked = true;
                    self.notice = None;
                    self.update.start(ui.ctx(), update::check);
                }
                if busy {
                    ui::spinner(ui);
                }
            });
            ui.horizontal_wrapped(ui::links);
        });
        self.records(ui);
        if self.settings != before {
            self.t.lang = self.settings.lang();
            self.tray_texts();
            self.save_settings();
        }
    }
    fn tray_texts(&self) {
        if let Some(t) = &self.tray {
            t.texts(&self.t);
        }
    }

    /// Everything that goes on working with the window closed, in one place.
    fn background(&mut self, ui: &mut Ui) {
        let all: Vec<_> = nav::SECTIONS.iter().flat_map(|s| s.items).filter_map(|i| Some((i, self.pages.get(i.id)?.background(&self.t)?))).collect();
        if all.is_empty() {
            return;
        }
        group(ui, self.t.tx("Em segundo plano", "In the background"), |ui| {
            for (i, b) in all {
                let (name, mut on) = (nav::name(&self.t, i.id), b.on);
                ui::setting(ui, i.icon, name, &format!("{}.", b.line.trim_end_matches('.')), |ui| ui::switch(ui, &mut on, name));
                if on != b.on && let Some(p) = self.pages.get_mut(i.id) {
                    p.set_background(on, ui.ctx());
                    take_over(&mut self.settings, i.id); // saved with the rest of the page
                }
            }
        });
    }

    /// For after formatting, or a second PC.
    fn carry(&mut self, ui: &mut Ui) {
        if let Some((brought, ok, said)) = self.ask_carry.poll() {
            self.brought |= brought;
            self.notice = Some((ok, said));
        }
        let (dir, t) = (settings::data_dir(), self.t.clone());
        let help = self.t.tx("Área de trabalho, overlay, atalhos, conversor, scripts e aparência. Senhas e servidores têm o próprio backup, na página deles.", "Desktop, overlay, shortcuts, converter, scripts and looks. Passwords and servers have their own backup, on their pages.");
        ui::setting(ui, "Laptop", self.t.tx("Suas preferências em um arquivo", "Your preferences in one file"), help, |ui| {
            let free = !self.ask_carry.running();
            if self.brought && ui::go(ui, "RotateCcw", self.t.tx("Reabrir agora", "Reopen now"), free).clicked() {
                self.reopen = true;
                ui::quit(ui.ctx());
            }
            if ui::act(ui, "Upload", self.t.tx("Trazer", "Bring"), free).clicked() {
                let (dir, t) = (dir.clone(), t.clone());
                self.ask_carry.open(ui.ctx(), move |d| {
                    let file = d.add_filter("DarkHub", &["json"]).pick_file()?;
                    // a preference file has some kilobytes
                    let small = std::fs::metadata(&file).is_ok_and(|m| m.len() < 16 << 20);
                    Some(match std::fs::read(&file).map(|b| if small { carry::receive(&dir, &b) } else { Ok(None) }) {
                        Ok(Ok(Some(n))) => (true, true, t.tx("Preferências de {n} ferramentas prontas. Elas entram quando o DarkHub abrir de novo.", "Preferences of {n} tools ready. They come in when DarkHub opens again.").replace("{n}", &n.to_string())),
                        Ok(Ok(None)) => (false, false, t.tx("Este arquivo não é de preferências do DarkHub. Nada mudou.", "This is not a file of DarkHub preferences. Nothing changed.").into()),
                        Ok(Err(e)) | Err(e) => (false, false, format!("{} {e}", t.tx("Não deu para trazer. Nada mudou:", "It could not be brought. Nothing changed:"))),
                    })
                });
            }
            if ui::act(ui, "Save", self.t.tx("Salvar", "Save"), free).clicked() {
                self.ask_carry.open(ui.ctx(), move |d| {
                    let file = d.set_file_name(t.tx("darkhub-preferencias.json", "darkhub-preferences.json")).add_filter("DarkHub", &["json"]).save_file()?;
                    settings::flush();
                    Some(match carry::pack(&dir).and_then(|(b, n)| settings::write_atomic(&file, &b).map(|()| n)) {
                        Ok(n) => (false, true, t.tx("Preferências de {n} ferramentas salvas.", "Preferences of {n} tools saved.").replace("{n}", &n.to_string())),
                        Err(e) => (false, false, format!("{} {e}", t.tx("Não deu para salvar:", "It could not be saved:"))),
                    })
                });
            }
        });
    }

    /// What went wrong, for a report on GitHub. Nothing is sent.
    fn records(&mut self, ui: &mut Ui) {
        if let Some(Ok(n)) = self.count_records.poll() {
            self.records = n;
        }
        let [crashes, stops] = self.records;
        if crashes + stops == 0 {
            return;
        }
        group(ui, self.t.tx("Diagnóstico", "Diagnostics"), |ui| {
            for (icon, n, name, help, file) in [
                ("Bug", crashes, self.t.tx("Falhas registradas", "Recorded failures"), self.t.tx("Uma página ou o DarkHub parou por um erro dele.", "A page or DarkHub stopped by an error of its own."), shell::crash_log()),
                ("Timer", stops, self.t.tx("Travadas registradas", "Recorded freezes"), self.t.tx("A janela levou mais de um quarto de segundo para responder.", "The window took more than a quarter of a second to answer."), shell::slow_log()),
            ] {
                if n > 0 {
                    ui::setting(ui, icon, &format!("{name}: {n}"), help, |ui| {
                        if ui::act(ui, "FileText", self.t.tx("Abrir registro", "Open record"), true).clicked() {
                            dh_core::sys::open_path(&file);
                        }
                    });
                }
            }
        });
    }

    fn opening(&mut self, ui: &mut Ui) {
        if std::mem::take(&mut self.look) {
            let count = |f: std::path::PathBuf| std::fs::read(f).map_or(0, |b| b.split(|c| *c == b'\n').filter(|l| l.starts_with(b"[2")).count());
            self.count_records.start(ui.ctx(), move || [count(shell::crash_log()), count(shell::slow_log())]);
            self.asking_autostart.start(ui.ctx(), shell::autostart);
        }
        let mut on = self.autostart.flatten().unwrap_or_default();
        let idle = !self.setting_autostart.running();
        let name = self.t.t("settings.startupToggle");
        let help = if self.autostart == Some(None) {
            self.t.tx("Não dá para ligar daqui: o DarkHub foi aberto com a senha de outra conta, e isto vale para a conta que entra no Windows.", "Not possible from here: DarkHub was opened with the password of another account, and this is for the account that signs in to Windows.")
        } else {
            self.t.tx("Abre quieto perto do relógio, já como administrador e sem perguntas.", "Opens quietly near the clock, already as administrator and with no questions.")
        };
        ui::setting(ui, "Power", name, help, |ui| match self.autostart {
            None => _ = ui::spinner(ui),
            Some(known) => _ = ui.add_enabled_ui(idle && known.is_some(), |ui| ui::switch(ui, &mut on, name)),
        });
        if self.autostart.flatten().is_some_and(|was| was != on) {
            self.notice = None;
            self.autostart = Some(Some(on));
            self.asking_autostart = ui::Job::default(); // an older answer on its way would turn the switch back
            self.setting_autostart.start(ui.ctx(), move || shell::set_autostart(on));
        }
        let name = self.t.t("settings.closeToTray");
        ui::setting(ui, "AppWindow", name, self.t.tx("O X esconde a janela. Para sair de vez, clique com o botão direito no ícone perto do relógio.", "The X hides the window. To really quit, right-click the icon near the clock."), |ui| ui::switch(ui, &mut self.settings.stay_in_tray, name));
        let name = self.t.tx("Menu só com ícones", "Icon-only menu");
        ui::setting(ui, "PanelLeft", name, self.t.tx("Mais espaço para a página. O nome aparece embaixo de cada ícone.", "More room for the page. The name shows under each icon."), |ui| ui::switch(ui, &mut self.settings.nav_collapsed, name));
    }

    fn language(&mut self, ui: &mut Ui) {
        let name = self.t.tx("Idioma do DarkHub", "Language of DarkHub");
        ui::setting(ui, "Globe", name, "", |ui| {
            ui::combo("lang").selected_text(if self.t.lang == Lang::Pt { "Português (Brasil)" } else { "English" }).show_ui(ui, |ui| {
                ui::choice(ui, &mut self.settings.language, "pt-BR".into(), "Português (Brasil)");
                ui::choice(ui, &mut self.settings.language, "en-US".into(), "English");
            });
        });
        let file = settings::data_dir().join(TRANSLATION);
        if let Some(read) = self.ask_import.poll() {
            self.notice = match read.and_then(|b| self.t.import(&b).map(|n| (n, b))) {
                Ok((n, b)) => {
                    self.tray_texts();
                    let file = file.clone();
                    self.keep_import.start(ui.ctx(), move || settings::write_atomic(&file, &b).map(|()| n).map_err(|e| e.to_string()));
                    None
                }
                Err(e) if e.is_empty() => Some((false, self.t.tx("Este arquivo não tem nenhum texto do DarkHub. Nada mudou.", "This file has no text of DarkHub. Nothing changed.").into())),
                Err(e) => Some((false, format!("{} {e}", self.t.tx("Não deu para ler a tradução. Nada mudou:", "The translation could not be read. Nothing changed:")))),
            };
        }
        if let Some(kept) = self.keep_import.poll() {
            self.notice = Some(match kept.unwrap_or_else(|()| Err("--".into())) {
                Ok(n) => (true, format!("{n} {}", self.t.tx("textos em uso.", "texts in use."))),
                Err(e) => (false, format!("{} {e}", self.t.tx("A tradução só vale até o DarkHub fechar, porque o arquivo não foi guardado:", "The translation only lasts until DarkHub closes, because the file was not kept:"))),
            });
        }
        if let Some(saved) = self.ask_model.poll() {
            self.notice = Some(match saved {
                Ok(()) => (true, self.t.tx("Modelo salvo. Traduza só o lado direito de cada linha e importe o arquivo aqui.", "Template saved. Translate only the right side of each line and import the file here.").into()),
                Err(e) => (false, e),
            });
        }
        ui::setting(ui, "Type", self.t.tx("Tradução da comunidade", "Community translation"), self.t.tx("Salve o modelo, traduza e importe: os textos do DarkHub passam a ser os seus.", "Save the template, translate it and import it: the texts of DarkHub become yours."), |ui| {
            if ui::act(ui, "Upload", self.t.tx("Importar", "Import"), true).clicked() {
                self.ask_import.open(ui.ctx(), |d| std::fs::read(d.add_filter("JSON", &["json"]).pick_file()?).map_err(|e| e.to_string()).into());
            }
            if ui::act(ui, "Save", self.t.tx("Salvar modelo", "Save template"), true).clicked() {
                let model = self.t.model();
                self.ask_model.open(ui.ctx(), move |d| std::fs::write(d.set_file_name("darkhub-translation.json").save_file()?, model).map_err(|e| e.to_string()).into());
            }
            if self.t.imported() && ui::act(ui, "Trash2", self.t.tx("Remover", "Remove"), true).clicked() {
                match std::fs::remove_file(&file) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => self.notice = Some((false, e.to_string())),
                    _ => {
                        self.t.clear_import();
                        self.tray_texts();
                    }
                }
            }
        });
        if self.t.imported() {
            ui.label(RichText::new(self.t.tx("Usando uma tradução importada.", "Using an imported translation.")).size(12.0).color(P.ok));
        }
    }
}
