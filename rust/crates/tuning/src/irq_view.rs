//! "Interrupts": how each device calls the processor, and the recommendation.
use crate::cores_view::ask;
use crate::cpu::Cpu;
use crate::irq::{self, Change, Device, Kind, Mine};
use crate::page::{Doors, Part, fact, small};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P, part};
use dh_core::ui;
use eframe::egui::{Color32, Label, RichText, Ui, vec2};

#[derive(Default)]
pub struct View {
    pub part: Part<Look>,
    asking: Option<bool>,
    /// Put back while DarkHub is open: that also waits for a restart, and nothing in the files says so any more.
    undone: bool,
}
pub struct Look {
    devices: Vec<Device>,
    /// What there is to change, by device.
    advice: Vec<(Device, Vec<Change>)>,
    mine: Mine,
    laptop: bool,
}
fn read(d: &Doors, cpu: &Cpu) -> Result<Look, String> {
    let mut devices = match &d.devices {
        Some(l) => l.clone(),
        None => irq::read(&d.root)?,
    };
    if d.devices.is_some() {
        for x in &mut devices {
            // the ones of a test begin with what they say, until something is written
            let first = x.set.clone();
            irq::fill(&d.root, x)?;
            x.set.msi = x.set.msi.or(first.msi);
        }
    }
    // shortcut: a desktop with a UPS on USB counts as a laptop here, and its cores stay with Windows
    let laptop = d.plans.battery();
    Ok(Look { advice: irq::advice(&devices, cpu, !laptop), devices, mine: irq::mine(), laptop })
}
fn look(k: Kind) -> (&'static str, Color32) {
    match k {
        Kind::Card => ("Gpu", part::gpu()),
        Kind::Network => ("Network", part::net()),
        Kind::Usb => ("Usb", part::cpu()),
        Kind::Audio => ("Headphones", part::ram()),
        Kind::Storage => ("HardDrive", part::disk()),
    }
}
fn change(t: &I18n, c: Change) -> String {
    match c {
        Change::Messages => t.tx("interrupção por mensagem (MSI)", "interrupt by message (MSI)").into(),
        Change::Priority => t.tx("prioridade alta", "high priority").into(),
        Change::Core(n, _) => t.tx("sempre no núcleo {n}", "always on core {n}").replace("{n}", &n.to_string()),
    }
}
fn list(t: &I18n, l: &[Change]) -> String {
    l.iter().map(|c| change(t, *c)).collect::<Vec<_>>().join(", ")
}
fn kind_now(t: &I18n, d: &Device) -> (String, Color32) {
    match d.now {
        Some((1, true)) => (t.tx("Por mensagem", "By message").into(), P.ok),
        Some((n, true)) => (t.tx("Por mensagem, {n}", "By message, {n}").replace("{n}", &n.to_string()), P.ok),
        Some((_, false)) => (t.tx("Por linha", "By line").into(), if d.able() && d.kind == Kind::Card { P.warn } else { P.text }),
        None => (t.tx("O Windows não disse", "Windows did not say").into(), P.muted),
    }
}
fn can(t: &I18n, d: &Device) -> String {
    let l: Vec<&str> = [(1, t.tx("linha", "line")), (2, "MSI"), (4, "MSI-X")].iter().filter(|x| d.can & x.0 != 0).map(|x| x.1).collect();
    if l.is_empty() { t.tx("Não disse", "Did not say").into() } else { l.join(", ") }
}
fn priority(t: &I18n, d: &Device) -> &'static str {
    match d.set.priority {
        Some(1) => t.tx("Baixa", "Low"),
        Some(2) => t.tx("Normal", "Normal"),
        Some(3) => t.tx("Alta", "High"),
        _ => t.tx("Padrão", "Default"),
    }
}
fn cores(t: &I18n, d: &Device, cpu: &Cpu) -> String {
    match (d.core(cpu), d.set.policy) {
        (Some(n), _) => t.tx("Núcleo {n}", "Core {n}").replace("{n}", &(n + 1).to_string()),
        (None, Some(4)) => t.tx("Alguns, escolhidos", "Some, chosen").into(),
        (None, Some(3 | 5)) => t.tx("Espalhada em todos", "Spread over all").into(),
        (None, Some(1 | 2)) => t.tx("Os mais próximos", "The closest ones").into(),
        _ => t.tx("O Windows decide", "Windows decides").into(),
    }
}

impl View {
    pub fn show(&mut self, ui: &mut Ui, t: &I18n, cpu: &Cpu, doors: &Doors) {
        let ctx = ui.ctx().clone();
        let (d, c) = (doors.clone(), cpu.clone());
        self.part.tick(&ctx, move || read(&d, &c));
        small(ui, t.tx("Cada peça chama o processador por uma interrupção. Por mensagem (MSI) é o jeito moderno, sem fila com outras peças. Acertar isto reduz picos de latência; o FPS médio quase não muda.", "Each part calls the processor with an interrupt. By message (MSI) is the modern way, without a queue with other parts. Getting this right reduces latency spikes; the average FPS hardly changes."), P.soft);
        ui.add_space(8.0);
        let busy = self.part.busy();
        let Some(l) = self.part.ready(ui, t) else { return };
        if l.devices.is_empty() {
            ui::empty(ui, "Route", t.tx("Nada para mostrar aqui", "Nothing to show here"), t.tx("O Windows não listou peças no barramento PCI. É o normal em uma máquina virtual.", "Windows listed no parts on the PCI bus. This is normal in a virtual machine."), |_| {});
            return;
        }
        let mut asking = self.asking;
        ui::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                if l.advice.is_empty() {
                    ui::icon(ui, "CheckCircle", 18.0, P.ok);
                    ui.label(RichText::new(t.tx("Já está como recomendado", "It is already as recommended")).font(theme::semibold(14.0)).color(P.strong));
                } else {
                    ui.label(RichText::new(match l.advice.len() { 1 => t.tx("Sugestão para uma peça", "A suggestion for one part").into(), n => t.tx("Sugestões para {n} peças", "Suggestions for {n} parts").replace("{n}", &n.to_string()) }).font(theme::semibold(14.0)).color(P.strong));
                    if ui::go(ui, "Zap", t.tx("Aplicar o recomendado", "Apply the recommended"), !busy).clicked() {
                        asking = Some(true);
                    }
                }
                if l.mine.any && ui::act(ui, "Undo2", t.tx("Voltar ao que era", "Back to what it was"), !busy).clicked() {
                    asking = Some(false);
                }
            });
            if !l.advice.is_empty() && !l.advice.iter().any(|x| x.1.contains(&Change::Messages)) {
                small(ui, t.tx("O que mais importa já está certo: as peças que podem usam mensagens. O que resta dá um ganho pequeno, e só com o processador muito ocupado.", "What matters most is already right: the parts that can use messages. What is left gives a small gain, and only with a very busy processor."), P.soft);
            }
            if l.mine.waits || self.undone && !l.mine.any && !busy {
                ui::notice(ui, P.warn, t.tx("Reinicie o PC para valer: o Windows só lê isto quando a peça liga.", "Restart the PC for it to count: Windows only reads this when the part starts."));
            }
            if cpu.spare().is_none() {
                small(ui, t.tx("Este processador tem poucos núcleos rápidos: separar um para cada peça tiraria do jogo, então os núcleos ficam com o Windows.", "This processor has few fast cores: setting one apart for each part would take it from the game, so Windows keeps choosing the cores."), P.muted);
            } else if l.laptop {
                small(ui, t.tx("Em notebook, os núcleos ficam com o Windows: um sempre acordado gastaria bateria.", "On a laptop Windows keeps choosing the cores: one that is always awake would use battery."), P.muted);
            }
        });
        ui.add_space(8.0);
        for d in &l.devices {
            let (icon, tint) = look(d.kind);
            ui::card(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui::glyph(ui, icon, tint, 34.0);
                    ui.add_space(4.0);
                    ui.add(Label::new(RichText::new(&d.name).font(theme::medium(14.0)).color(P.strong)).truncate());
                });
                ui.add_space(4.0);
                let (now, color) = kind_now(t, d);
                let facts = [(t.tx("Interrupção", "Interrupt"), now, color), (t.tx("A peça aceita", "The part accepts"), can(t, d), P.text), (t.tx("Prioridade", "Priority"), priority(t, d).into(), P.text), (t.tx("Núcleos", "Cores"), cores(t, d, cpu), P.text)];
                let wide = (ui.available_width() - 3.0 * ui.spacing().item_spacing.x) / 4.0;
                ui.horizontal_top(|ui| {
                    for (n, v, c) in &facts {
                        ui.allocate_ui(vec2(wide, 0.0), |ui| {
                            ui.set_width(wide);
                            fact(ui, n, v, *c);
                        });
                    }
                });
                if let Some((_, c)) = l.advice.iter().find(|x| x.0.id == d.id) {
                    small(ui, &format!("{} {}", t.tx("Recomendado:", "Recommended:"), list(t, c)), P.ok);
                } else if d.kind == Kind::Storage {
                    small(ui, t.tx("Só para ver: um erro aqui impediria o Windows de ligar, e o driver já cuida disso.", "Only to look at: a mistake here would keep Windows from starting, and the driver already takes care of it."), P.muted);
                } else if d.kind == Kind::Audio && !d.messages() && d.able() {
                    small(ui, t.tx("O driver de som pede a interrupção por linha, e forçar outra pode tirar o som. Fica como está.", "The sound driver asks for the interrupt by line, and forcing another may take the sound away. It stays as it is."), P.muted);
                }
            });
        }
        let mut go = None;
        if asking == Some(true) {
            let r = ask(&ctx, t, t.tx("Mudar as interrupções destas peças?", "Change the interrupts of these parts?"), t.tx("Aplicar", "Apply"), |ui| {
                for (d, c) in &l.advice {
                    small(ui, &format!("{}: {}.", d.name, list(t, c)), P.text);
                }
                ui.add_space(4.0);
                small(ui, t.tx("Vale depois de reiniciar o PC. Os valores de agora ficam guardados, e Voltar ao que era põe cada um de volta.", "It counts after the PC restarts. The current values are kept, and Back to what it was puts each one back."), P.soft);
                if l.advice.iter().any(|x| x.0.kind == Kind::Network && x.1.iter().any(|c| matches!(c, Change::Core(..)))) {
                    small(ui, t.tx("A rede em um núcleo só pode limitar downloads acima de 1 Gb/s.", "The network on a single core may limit downloads above 1 Gb/s."), P.warn);
                }
            });
            match r {
                Some(true) => (go, asking) = (Some(Some(l.advice.clone())), None),
                Some(false) => asking = None,
                None => {}
            }
        } else if asking == Some(false) {
            match ask(&ctx, t, t.tx("Voltar as interrupções ao que eram?", "Put the interrupts back as they were?"), t.tx("Voltar", "Put back"), |ui| small(ui, t.tx("Cada valor volta exatamente ao que era antes do DarkHub. Vale depois de reiniciar o PC.", "Each value goes back exactly to what it was before DarkHub. It counts after the PC restarts."), P.text)) {
                Some(true) => (go, asking) = (Some(None), None),
                Some(false) => asking = None,
                None => {}
            }
        }
        self.asking = asking;
        if let Some(what) = go {
            let root = doors.root.clone();
            self.undone = what.is_none();
            self.part.run(&ctx, move || what.map_or_else(|| irq::back(&root), |l| irq::apply(&root, &l)));
        }
    }
}
