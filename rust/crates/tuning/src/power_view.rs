//! "Power": the plan of DarkHub beside the one in use.
use crate::cores_view::ask;
use crate::cpu::Cpu;
use crate::page::{Doors, Part, small};
use crate::power::{self, State, What};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P, part};
use dh_core::ui;
use eframe::egui::{Label, RichText, Ui, vec2};

#[derive(Default)]
pub struct View {
    pub part: Part<State>,
    asking: Option<bool>,
}

fn name(t: &I18n, w: What) -> &'static str {
    match w {
        What::Parking => t.tx("Núcleos acordados", "Cores awake"),
        What::MaxCores => t.tx("Máximo de núcleos", "Most cores"),
        What::Preference => t.tx("Preferência de energia", "Energy preference"),
        What::Boost => t.tx("Turbo", "Boost"),
        What::Floor => t.tx("Velocidade mínima", "Lowest speed"),
        What::Latency => t.tx("Resposta a tarefas urgentes", "Reply to urgent tasks"),
        What::Threads => t.tx("Onde rodam os programas", "Where programs run"),
        What::ShortThreads => t.tx("Onde rodam as tarefas curtas", "Where short tasks run"),
        What::Pcie => t.tx("Economia do PCI Express", "PCI Express saving"),
        What::Usb => t.tx("Suspensão do USB", "USB suspend"),
        What::Disk => t.tx("Desligar o disco parado", "Turn the idle disk off"),
    }
}
fn why(t: &I18n, w: What, parks: bool, own: bool) -> &'static str {
    match w {
        What::Parking if parks => t.tx("Fica como no Equilibrado: durante o jogo o Windows põe um CCD para dormir, e o jogo fica no outro.", "Stays as in Balanced: during a game Windows puts one CCD to sleep, and the game stays on the other."),
        What::MaxCores => t.tx("Todos podem ser usados; quem dorme acorda quando faz falta.", "All may be used; the ones asleep wake up when needed."),
        What::Parking => t.tx("Nenhum núcleo dorme, então o jogo não espera um acordar.", "No core sleeps, so the game does not wait for one to wake up."),
        What::Preference => t.tx("Zero pede velocidade; números maiores pedem economia.", "Zero asks for speed; higher numbers ask for saving."),
        What::Boost => t.tx("Sobe logo para o clock máximo quando há trabalho.", "Goes up to the top clock as soon as there is work."),
        What::Floor if own => t.tx("Seu processador sobe sozinho em milissegundos: preso no máximo só esquentaria.", "Your processor goes up by itself in milliseconds: held at the top it would only run hotter."),
        What::Floor => t.tx("Um processador desta idade demora a subir, então fica no máximo.", "A processor of this age is slow to go up, so it stays at the top."),
        What::Latency => t.tx("Vai ao máximo quando um programa avisa que não pode esperar.", "Goes to the top when a program says that it cannot wait."),
        What::Threads | What::ShortThreads => t.tx("Os núcleos rápidos primeiro; os eficientes ajudam quando eles enchem.", "The fast cores first; the efficient ones help when those are full."),
        What::Pcie => t.tx("A placa de vídeo e o NVMe não precisam acordar a conexão.", "The graphics card and the NVMe do not have to wake the link up."),
        What::Usb => t.tx("Mouse, teclado e headset não dormem.", "Mouse, keyboard and headset do not sleep."),
        What::Disk => t.tx("Evita a pausa de segundos de um HD que volta a girar.", "Avoids the pause of seconds of a hard disk that spins up again."),
    }
}
fn value(t: &I18n, w: What, v: u32) -> String {
    let off = t.tx("Desligada", "Off");
    match (w, v) {
        (What::Parking, 100) => t.tx("Todos", "All").into(),
        (What::Boost, _) => [t.tx("Desligado", "Off"), t.tx("Ligado", "On"), t.tx("Agressivo", "Aggressive"), t.tx("Eficiente", "Efficient"), t.tx("Eficiente agressivo", "Efficient aggressive"), t.tx("Agressivo garantido", "Aggressive guaranteed"), t.tx("Eficiente garantido", "Efficient guaranteed")].get(v as usize).map_or_else(|| v.to_string(), |s| (*s).into()),
        (What::Threads | What::ShortThreads, _) => [t.tx("Todos os núcleos", "All cores"), t.tx("Só os rápidos", "Fast only"), t.tx("Rápidos primeiro", "Fast first"), t.tx("Só os eficientes", "Efficient only"), t.tx("Eficientes primeiro", "Efficient first"), t.tx("Automático", "Automatic")].get(v as usize).map_or_else(|| v.to_string(), |s| (*s).into()),
        (What::Pcie | What::Usb, 0) => off.into(),
        (What::Usb, _) => t.tx("Ligada", "On").into(),
        (What::Pcie, 1) => t.tx("Moderada", "Moderate").into(),
        (What::Pcie, _) => t.tx("Máxima", "Maximum").into(),
        (What::Disk, 0) => t.tx("Nunca", "Never").into(),
        (What::Disk, s) => format!("{} min", s / 60),
        _ => format!("{v}%"),
    }
}

impl View {
    pub fn show(&mut self, ui: &mut Ui, t: &I18n, cpu: &Cpu, doors: &Doors) {
        let ctx = ui.ctx().clone();
        let (p, c) = (doors.plans.clone(), cpu.clone());
        self.part.tick(&ctx, move || power::read(&*p, &c));
        small(ui, t.tx("Um plano de energia próprio para jogar, com os ajustes que o Windows esconde. Vale só com o PC na tomada.", "A power plan of its own for games, with the settings that Windows hides. It only counts while the PC is plugged in."), P.soft);
        ui.add_space(8.0);
        let busy = self.part.busy();
        let Some(s) = self.part.ready(ui, t) else { return };
        let mut asking = self.asking;
        let parks = cpu.parks();
        ui::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui::glyph(ui, if s.battery { "Battery" } else { "Plug" }, if s.used { P.ok } else { part::ram() }, 40.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    small(ui, t.tx("Plano em uso", "Plan in use"), P.muted);
                    ui.label(RichText::new(&s.plan).font(theme::display(17.0)).color(P.strong));
                });
            });
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if s.used {
                    if ui::act(ui, "Undo2", &t.tx("Voltar para {p}", "Back to {p}").replace("{p}", &s.before), !busy).clicked() {
                        asking = Some(false);
                    }
                } else {
                    if ui::go(ui, "Zap", if s.made { t.tx("Usar o plano DarkHub", "Use the DarkHub plan") } else { t.tx("Criar e usar o plano DarkHub", "Create and use the DarkHub plan") }, !busy).clicked() {
                        asking = Some(true);
                    }
                    if s.made && ui::act(ui, "Trash2", t.tx("Apagar o plano DarkHub", "Delete the DarkHub plan"), !busy).clicked() {
                        asking = Some(false);
                    }
                }
            });
            if parks {
                let has = if cpu.stacked() { t.tx("Seu processador tem 3D V-Cache e dois CCDs (blocos de núcleos).", "Your processor has 3D V-Cache and two CCDs (blocks of cores).") } else { t.tx("Seu processador tem dois CCDs (blocos de núcleos).", "Your processor has two CCDs (blocks of cores).") };
                let rest = t.tx("Ele precisa que o Windows possa pôr núcleos para dormir durante o jogo, e o Alto desempenho impede isso. Por isso o plano DarkHub parte do Equilibrado aqui e não mexe no processador.", "It needs Windows to be able to put cores to sleep during a game, and High performance prevents that. So here the DarkHub plan starts from Balanced and leaves the processor alone.");
                ui::notice(ui, P.sky, &format!("{has} {rest}"));
                if s.strong && s.used {
                    ui::notice(ui, P.warn, t.tx("Este plano DarkHub foi feito para outro processador. Volte ao plano de antes e crie-o de novo.", "This DarkHub plan was made for another processor. Go back to the plan of before and create it again."));
                } else if s.strong {
                    ui::notice(ui, P.warn, t.tx("O plano em uso é da família Alto desempenho: neste processador, os jogos podem rodar no CCD errado. O Equilibrado ou o plano DarkHub resolvem.", "The plan in use is of the High performance family: on this processor games may run on the wrong CCD. Balanced or the DarkHub plan solve it."));
                }
            } else {
                small(ui, t.tx("O custo: parado, o PC gasta alguns watts a mais e fica um pouco mais quente. O ganho aparece em jogos que o processador segura.", "The cost: idle, the PC uses a few more watts and runs a little warmer. The gain shows in games that the processor holds back."), P.warn);
            }
            if s.battery {
                small(ui, t.tx("Na bateria nada muda: o plano copia os valores do que você usa hoje.", "On battery nothing changes: the plan copies the values of the one you use today."), P.muted);
            }
            if !s.used && s.rows.iter().all(|r| close(r.what, r.now, r.then)) {
                small(ui, t.tx("O plano em uso já tem praticamente os mesmos valores: criar outro não vai dar mais FPS.", "The plan in use already has practically the same values: creating another will not give more FPS."), P.ok);
            }
        });
        ui.add_space(8.0);
        table(ui, t, s, parks, cpu.own_speed);
        let mut go = None;
        if asking == Some(true) {
            match ask(&ctx, t, t.tx("Usar o plano DarkHub?", "Use the DarkHub plan?"), t.tx("Usar o plano", "Use the plan"), |ui| {
                small(ui, &t.tx("O Windows ganha um plano novo com os valores desta tabela e passa a usá-lo. O plano {p} fica guardado como está, e você volta a ele por aqui.", "Windows gets a new plan with the values of this table and starts to use it. The plan {p} stays as it is, and you go back to it from here.").replace("{p}", &s.plan), P.text);
                small(ui, t.tx("Suspensão, tela e botões continuam como hoje.", "Sleep, screen and buttons stay as today."), P.soft);
            }) {
                Some(true) => (go, asking) = (Some(true), None),
                Some(false) => asking = None,
                None => {}
            }
        } else if asking == Some(false) {
            let text = if s.used { t.tx("O Windows volta a usar o plano {p}, e o plano DarkHub é apagado.", "Windows uses the plan {p} again, and the DarkHub plan is deleted.").replace("{p}", &s.before) } else { t.tx("O plano em uso continua o mesmo; só o do DarkHub é apagado.", "The plan in use stays the same; only the one of DarkHub is deleted.").into() };
            match ask(&ctx, t, t.tx("Tirar o plano DarkHub?", "Remove the DarkHub plan?"), if s.used { t.tx("Voltar", "Go back") } else { t.tx("Apagar", "Delete") }, |ui| small(ui, &text, P.text)) {
                Some(true) => (go, asking) = (Some(false), None),
                Some(false) => asking = None,
                None => {}
            }
        }
        self.asking = asking;
        if let Some(on) = go {
            let (p, c) = (doors.plans.clone(), cpu.clone());
            self.part.run(&ctx, move || if on { power::make(&*p, &c) } else { power::back(&*p) });
        }
    }
}
/// No difference that a game would notice.
fn close(w: What, now: Option<u32>, then: u32) -> bool {
    match (w, now) {
        (_, None) => false,
        (What::Latency, Some(n)) => n >= 90,
        (What::Floor, Some(n)) if then < 100 => n <= 20,
        (_, Some(n)) => n == then,
    }
}
fn table(ui: &mut Ui, t: &I18n, s: &State, parks: bool, own: bool) {
    ui::card(ui, |ui| {
        ui.set_width(ui.available_width());
        let gap = 16.0;
        let wide = ui.available_width() - gap * 3.0;
        // on a narrow window the reason goes below its line
        let narrow = wide < 620.0;
        let share: &[f32] = if narrow { &[0.44, 0.28, 0.28] } else { &[0.23, 0.17, 0.17, 0.43] };
        let line = |ui: &mut Ui, cells: [RichText; 4]| {
            let mut last = None;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (n, c) in cells.into_iter().enumerate() {
                    match share.get(n) {
                        Some(w) => _ = ui.allocate_ui(vec2(wide * w, 0.0), |ui| {
                            ui.set_width(wide * w);
                            ui.add(Label::new(c).wrap());
                        }),
                        None => last = Some(c),
                    }
                }
            });
            if let Some(c) = last && !c.is_empty() {
                ui.add(Label::new(c).wrap());
            }
        };
        ui.spacing_mut().item_spacing.y = 6.0;
        let h = |s: &str| RichText::new(s).size(11.5).color(P.muted);
        line(ui, [h(t.tx("Ajuste", "Setting")), h(if s.used { &s.before } else { t.tx("Agora", "Now") }), h("DarkHub"), h(if narrow { "" } else { t.tx("Para que serve", "What for") })]);
        for r in &s.rows {
            ui.separator();
            let same = r.now == Some(r.then);
            line(ui, [RichText::new(name(t, r.what)).font(theme::medium(13.0)).color(P.text), RichText::new(r.now.map_or("--".into(), |v| value(t, r.what, v))).size(13.0).color(P.soft), RichText::new(value(t, r.what, r.then)).font(theme::medium(13.0)).color(if same { P.soft } else { P.ok }), RichText::new(why(t, r.what, parks, own)).size(12.5).color(P.soft)]);
        }
    });
}
