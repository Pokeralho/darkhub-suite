//! "NVIDIA card": the profile of the driver for all games or for one.
use crate::games;
use crate::nvidia::{self, Knob, Now};
use crate::page::{Base, Part, named, small};
use dh_core::i18n::I18n;
use dh_core::theme::P;
use dh_core::ui;
use eframe::egui::Ui;
use std::collections::HashMap;

#[derive(Default)]
pub struct View {
    /// The settings, and all the places where DarkHub changed something.
    pub part: Part<(Vec<Now>, Vec<String>)>,
    /// Program of the profile; empty: all games.
    exe: String,
    /// Chosen and not applied yet.
    wants: HashMap<Knob, usize>,
}

fn icon(k: Knob) -> &'static str {
    match k {
        Knob::Power => "Zap",
        Knob::Latency => "Timer",
        Knob::Rebar => "Expand",
        Knob::Threads => "Layers",
        Knob::Texture => "Gauge",
        Knob::Cache => "HardDrive",
    }
}
fn name(t: &I18n, k: Knob) -> &'static str {
    match k {
        Knob::Power => t.tx("Energia da placa", "Power of the card"),
        Knob::Latency => t.tx("Modo de baixa latência", "Low latency mode"),
        Knob::Rebar => "Resizable BAR",
        Knob::Threads => t.tx("Otimização de threads", "Threaded optimization"),
        Knob::Texture => t.tx("Qualidade da filtragem de textura", "Texture filtering quality"),
        Knob::Cache => t.tx("Tamanho do cache de shaders", "Shader cache size"),
    }
}
fn help(t: &I18n, k: Knob) -> &'static str {
    match k {
        Knob::Power => t.tx("O máximo segura o clock alto e evita quedas em jogos leves. Gasta e esquenta mais, até na área de trabalho se for para todos os jogos.", "The maximum holds the clock high and avoids drops in light games. It uses more power and heat, even on the desktop when set for all games."),
        Knob::Latency => t.tx("Menos quadros na fila entre o processador e a placa. Só em jogos DirectX 9 e 11; com NVIDIA Reflex no jogo, use o Reflex.", "Fewer frames in the queue between the processor and the card. Only in DirectX 9 and 11 games; with NVIDIA Reflex in the game, use Reflex."),
        Knob::Rebar => t.tx("O processador acessa toda a memória da placa. Uns jogos ganham, outros perdem: meça. Precisa estar ligado na BIOS.", "The processor reaches all the memory of the card. Some games gain, others lose: measure. It must be on in the BIOS."),
        Knob::Threads => t.tx("O driver usa mais núcleos. Só em jogos OpenGL, como Minecraft Java e emuladores.", "The driver uses more cores. Only in OpenGL games, such as Minecraft Java and emulators."),
        Knob::Texture => t.tx("Menos qualidade dá um ganho pequeno, que em placas atuais quase não aparece.", "Less quality gives a small gain, which hardly shows on current cards."),
        Knob::Cache => t.tx("Com muitos jogos instalados, um cache maior evita compilar shaders de novo, e com isso engasgos. Usa espaço no disco.", "With many games installed, a larger cache avoids compiling shaders again, and with that stutters. It uses disk space."),
    }
}
/// In the order of `Knob::table`.
fn choices(t: &I18n, k: Knob) -> Vec<&'static str> {
    let (auto, on, off) = (t.tx("Automático", "Automatic"), t.tx("Ligado", "On"), t.tx("Desligado", "Off"));
    match k {
        Knob::Power => vec![t.tx("Normal", "Normal"), t.tx("Desempenho máximo", "Maximum performance"), t.tx("Adaptativo", "Adaptive")],
        Knob::Latency => vec![off, on, "Ultra"],
        Knob::Rebar | Knob::Threads => vec![auto, on, off],
        Knob::Texture => vec![t.tx("Qualidade", "Quality"), t.tx("Alta qualidade", "High quality"), t.tx("Desempenho", "Performance"), t.tx("Alto desempenho", "High performance")],
        Knob::Cache => vec![t.tx("Padrão do driver", "Driver default"), "10 GB", "100 GB", t.tx("Sem limite", "No limit")],
    }
}

impl View {
    pub fn show(&mut self, ui: &mut Ui, t: &I18n, base: &Base) {
        let (Some(d), ctx) = (&base.driver, ui.ctx().clone()) else { return };
        let (driver, exe) = (d.clone(), self.exe.clone());
        self.part.tick(&ctx, move || Ok((nvidia::read(&*driver, &exe)?, nvidia::changed())));
        small(ui, t.tx("O perfil do driver, o mesmo do Painel de Controle da NVIDIA. O que você escolher para um jogo vale mais que o de todos. Feche e abra o jogo para valer.", "The profile of the driver, the same one of the NVIDIA Control Panel. What you choose for one game counts over the one of all games. Close and open the game for it to count."), P.soft);
        ui.add_space(8.0);
        let all = t.tx("Todos os jogos", "All games");
        let of = |exe: &str| base.games.iter().find(|(g, _)| g.exe == exe).map_or(games::file_name(exe), |(g, _)| &g.name).to_string();
        // changed here and not in the library any more: the only way back is through this list
        let gone: Vec<String> = self.part.got.iter().flatten().flat_map(|g| &g.1).filter(|x| !x.is_empty() && !base.games.iter().any(|(g, _)| g.exe.eq_ignore_ascii_case(x))).cloned().collect();
        let mut to = self.exe.clone();
        ui.horizontal(|ui| {
            small(ui, t.tx("Vale para", "Applies to"), P.text);
            ui.add_enabled_ui(!self.part.doing.running(), |ui| {
                let now = if to.is_empty() { all.to_string() } else { of(&to) };
                let list = ui::combo("nvidia-game").selected_text(&now).width(260.0).show_ui(ui, |ui| {
                    ui::choice(ui, &mut to, String::new(), all);
                    for (g, _) in &base.games {
                        ui::choice(ui, &mut to, g.exe.clone(), g.name.as_str());
                    }
                    for x in &gone {
                        ui::choice(ui, &mut to, x.clone(), games::file_name(x));
                    }
                });
                named(&list.response, &format!("{}: {now}", t.tx("Vale para", "Applies to")));
            });
            ui::badge(ui, &format!("Driver {}.{:02}", d.version() / 100, d.version() % 100), P.soft);
        });
        if to != self.exe {
            (self.exe, self.part, self.wants) = (to, Part::default(), HashMap::new());
            ctx.request_repaint();
            return;
        }
        let (busy, game) = (self.part.busy(), !self.exe.is_empty());
        let Some((l, changed)) = self.part.ready(ui, t) else { return };
        let (mut undo, mut go) = (None, false);
        ui::card(ui, |ui| {
            ui.set_width(ui.available_width());
            for (n, x) in l.iter().enumerate() {
                if n > 0 {
                    ui.separator();
                }
                let words = choices(t, x.knob);
                let now = x.choice;
                let from = match (x.mine, x.own, game) {
                    (true, ..) => t.tx("Mudado pelo DarkHub.", "Changed by DarkHub."),
                    (_, true, _) => t.tx("Escolhido por você ou por outro programa.", "Chosen by you or by another program."),
                    (_, _, true) => t.tx("Vem do perfil da NVIDIA ou de todos os jogos.", "Comes from NVIDIA's profile or from all games."),
                    _ => t.tx("Padrão do driver.", "Default of the driver."),
                };
                ui::setting(ui, icon(x.knob), name(t, x.knob), &format!("{} {from}", help(t, x.knob)), |ui| {
                    let mut want = self.wants.get(&x.knob).copied().or(now);
                    let text = want.map_or(t.tx("Outro valor", "Another value"), |c| words[c]);
                    ui.add_enabled_ui(!busy, |ui| {
                        if x.mine && ui::icon_button(ui, "Undo2", &t.tx("Voltar ao que era: {n}", "Back to what it was: {n}").replace("{n}", name(t, x.knob))).clicked() {
                            undo = Some(Some(x.knob));
                        }
                        let list = ui::combo(("nvidia", x.knob)).selected_text(text).width(178.0).show_ui(ui, |ui| {
                            for (c, w) in words.iter().enumerate() {
                                ui::choice(ui, &mut want, Some(c), *w);
                            }
                        });
                        named(&list.response, &format!("{}: {text}", name(t, x.knob)));
                    });
                    match want {
                        Some(c) if want != now => _ = self.wants.insert(x.knob, c),
                        _ => _ = self.wants.remove(&x.knob),
                    }
                });
            }
        });
        if game && !Knob::Rebar.fits(true, d.version()) {
            small(ui, t.tx("O Resizable BAR por jogo aparece aqui com o driver 616.56 ou mais novo.", "Resizable BAR per game shows here with driver 616.56 or newer."), P.muted);
        }
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            let n = self.wants.len();
            let text = match n { 0 => t.tx("Aplicar", "Apply").into(), 1 => t.tx("Aplicar 1 mudança", "Apply 1 change").into(), n => t.tx("Aplicar {n} mudanças", "Apply {n} changes").replace("{n}", &n.to_string()) };
            go = ui::go(ui, "Check", &text, n > 0 && !busy).clicked();
            if n > 0 && ui::button(ui, t.tx("Descartar", "Discard"), !busy).clicked() {
                self.wants.clear();
            }
            if l.iter().any(|x| x.mine) && ui::act(ui, "Undo2", t.tx("Voltar tudo ao que era", "Put all back as it was"), !busy).clicked() {
                undo = Some(None);
            }
        });
        let others: Vec<String> = changed.iter().filter(|x| **x != self.exe).map(|x| if x.is_empty() { all.into() } else { of(x) }).collect();
        if !others.is_empty() {
            small(ui, &t.tx("O DarkHub também mudou: {l}.", "DarkHub also changed: {l}.").replace("{l}", &others.join(", ")), P.muted);
        }
        let (d, exe) = (d.clone(), self.exe.clone());
        if let Some(k) = undo {
            self.wants.clear();
            self.part.run(&ctx, move || nvidia::back(&*d, &exe, k));
        } else if go {
            let (wants, name) = (std::mem::take(&mut self.wants), of(&exe));
            self.part.run(&ctx, move || wants.into_iter().try_for_each(|(k, c)| nvidia::apply(&*d, &exe, &name, k, c)));
        }
    }
}
