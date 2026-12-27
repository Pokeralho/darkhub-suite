//! FPS máximo: what this PC still leaves behind, the clocks of the graphics card, and guides to overclock the card, the
//! processor and the memory with the numbers of this very hardware, up to the screens of its own BIOS.
use crate::bios::{self, Setting};
use crate::fps::{self, Id, Is, Limit, Maker, Scan};
use crate::gpu_oc::{self, Card, No, State, TUNER, Tune};
use crate::know::{self, Family, Limits, Line, Setup};
use crate::dies::{self, Die, Spd, Sure};
use crate::timings;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P, part};
use dh_core::ui::{self, Job, Metric};
use dh_core::{Cx, motion, nav, sys};
use dh_optimizer::engine::engine;
use eframe::egui::{self, Color32, Label, RichText, Role, Sense, Ui, WidgetInfo, vec2};
use std::time::Instant;

#[derive(Default, Clone, Copy, Debug, PartialEq)]
enum Tab {
    #[default]
    Overview,
    Card,
    Processor,
    Memory,
    Bios,
}

#[derive(Default)]
pub struct Page {
    tab: Tab,
    scan: Option<Scan>,
    look: Job<Scan>,
    fixing: Job<Vec<(Id, Result<bool, String>)>>,
    failed: Vec<(Id, String)>,
    /// Something that was turned on waits for a restart.
    after: bool,
    /// What the sliders say, until it is put on the card.
    tune: Option<Tune>,
    asked: bool,
    /// Which suggestion is on the screen.
    setup: Setup,
    /// One of them waits for the person to check it against their own PC.
    agree: Option<Agree>,
    /// Speed, chip and CL of the timings; `None`: those of the kit.
    speed: Option<u32>,
    chip: Option<usize>,
    cl: Option<u32>,
    /// What the memory modules said of their chips; `None`: not asked yet.
    spd: Option<Result<Vec<Spd>, dies::Why>>,
    asking: Job<Result<Vec<Spd>, dies::Why>>,
    /// "Go up by hand" was clicked: the sliders open.
    by_hand: bool,
    /// What the person copied from the label of the modules.
    label: String,
    /// The question before the restart into the BIOS is open.
    leaving: bool,
    restart: Job<Result<(), String>>,
    refused: Option<String>,
    /// The setting of the BIOS with its steps open.
    open: Option<&'static str>,
}

/// What happens after the yes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Todo {
    Card(Tune),
    /// The setting of the BIOS to open.
    Bios(&'static str),
}
/// The suggestion comes from what DarkHub read; whether it fits, only the person knows.
struct Agree {
    todo: Todo,
    values: String,
    /// Each one must be ticked.
    checks: Vec<(String, bool)>,
}

fn tx(t: &I18n, s: [&'static str; 2]) -> &'static str {
    t.tx(s[0], s[1])
}
fn small(ui: &mut Ui, text: &str, color: Color32) {
    ui.add(Label::new(RichText::new(text).size(12.5).color(color)).wrap());
}

const BY_HAND: [&str; 2] = ["Só a BIOS muda isto: o DarkHub mostra o caminho e reinicia lá, e quem altera é você.", "Only the BIOS changes this: DarkHub shows the path and restarts there, and you are the one who changes it."];
const RISK: [&str; 2] = ["Isto é um overclock: a peça trabalha acima do padrão. Pode travar o PC, esquentar mais e, em algumas marcas, afetar a garantia.", "This is an overclock: the part works above its standard. It can crash the PC, run hotter and, with some makers, affect the warranty."];

/// Icon and name of each check.
fn about(i: Id) -> (&'static str, [&'static str; 2]) {
    match i {
        Id::Memory => ("MemoryStick", ["Velocidade da memória", "Memory speed"]),
        Id::Channel => ("Layers", ["Memória em dois canais", "Dual-channel memory"]),
        Id::Refresh => ("Monitor", ["Hz do monitor", "Hz of the display"]),
        Id::Cable => ("Plug", ["Monitor na placa de vídeo", "Display on the graphics card"]),
        Id::Rebar => ("Expand", ["Resizable BAR", "Resizable BAR"]),
        Id::Isolation => ("ShieldAlert", ["Integridade da memória", "Memory integrity"]),
        Id::Hags => ("Gpu", ["Agendamento pela placa de vídeo", "GPU scheduling"]),
        Id::GameMode => ("Gamepad2", ["Modo de Jogo", "Game Mode"]),
        Id::Windowed => ("AppWindow", ["Jogos em janela mais rápidos", "Faster windowed games"]),
        Id::Plan => ("Zap", ["Plano de energia", "Power plan"]),
        Id::Bios => ("Chip", ["Versão da BIOS", "BIOS version"]),
    }
}
/// How it is, and what there is to gain.
fn says(t: &I18n, s: &Scan, i: Id) -> String {
    let good = s.is(i) == Is::Good;
    match i {
        Id::Memory => {
            let (now, sold) = s.memory().unwrap_or_default();
            if good {
                t.tx("Está a {n} MT/s, tudo o que o kit promete.", "It runs at {n} MT/s, all that the kit promises.").replace("{n}", &now.to_string())
            } else {
                t.tx("Está a {n} MT/s e foi vendida para {m} MT/s. Ligue o perfil XMP ou EXPO na BIOS: é o maior ganho de graça em jogos.", "It runs at {n} MT/s and was sold for {m} MT/s. Turn the XMP or EXPO profile on in the BIOS: it is the largest free gain in games.").replace("{n}", &now.to_string()).replace("{m}", &sold.to_string())
            }
        }
        Id::Channel if good => t.tx("{n} módulos dividem o trabalho.", "{n} modules share the work.").replace("{n}", &s.modules().count().to_string()),
        Id::Channel => t.tx("Só um módulo: a memória anda na metade da largura. Um segundo módulo igual dá mais FPS mínimo do que quase qualquer ajuste.", "Only one module: the memory works at half its width. A second equal module gives more minimum FPS than almost any tweak.").into(),
        Id::Refresh => match s.slow_screen() {
            None => t.tx("Já mostra tudo o que consegue nesta resolução.", "It already shows all it can at this resolution.").into(),
            Some((_, now, best)) => t.tx("Está em {n} Hz e aceita {m} Hz. O jogo pode fazer mais quadros, mas você não os vê.", "It is at {n} Hz and takes {m} Hz. The game may make more frames, but you do not see them.").replace("{n}", &now.to_string()).replace("{m}", &best.to_string()),
        },
        Id::Cable if good => t.tx("O cabo está na placa certa.", "The cable is on the right card.").into(),
        Id::Cable => t.tx("O cabo está na placa-mãe, e o jogo passa pelo vídeo do processador. Ligue-o na placa de vídeo.", "The cable is on the motherboard, and the game goes through the graphics of the processor. Plug it into the graphics card.").into(),
        Id::Rebar if good => t.tx("O processador enxerga toda a memória da placa.", "The processor sees all the memory of the card.").into(),
        Id::Rebar => t.tx("Está desligado na BIOS. Com ele, o processador enxerga toda a memória da placa: alguns jogos ganham até 10%.", "It is off in the BIOS. With it the processor sees all the memory of the card: some games gain up to 10%.").into(),
        Id::Isolation if good => t.tx("Não está rodando, então não tira FPS.", "It is not running, so it takes no FPS.").into(),
        Id::Isolation => t.tx("Protege o Windows contra drivers maliciosos e tira alguns FPS em jogos que dependem do processador. Desligar é uma troca: decida você.", "It protects Windows against malicious drivers and takes some FPS in games that depend on the processor. Turning it off is a trade: you decide.").into(),
        Id::Hags if good => t.tx("Ligado. O DLSS Frame Generation precisa dele.", "On. DLSS Frame Generation needs it.").into(),
        Id::Hags => t.tx("Desligado. Ele alivia o processador, e o DLSS Frame Generation não funciona sem ele. Vale depois de reiniciar.", "Off. It relieves the processor, and DLSS Frame Generation does not work without it. It counts after a restart.").into(),
        Id::GameMode if good => t.tx("O Windows dá a vez ao jogo e segura as atualizações.", "Windows gives way to the game and holds updates.").into(),
        Id::GameMode => t.tx("Está desligado: o Windows pode instalar drivers e atualizações no meio do jogo.", "It is off: Windows may install drivers and updates in the middle of the game.").into(),
        Id::Windowed if good => t.tx("Jogos sem borda têm a mesma resposta da tela cheia.", "Borderless games answer as fast as full screen.").into(),
        Id::Windowed => t.tx("Jogos DirectX 10 e 11 sem borda ganham a resposta da tela cheia, com VRR.", "Borderless DirectX 10 and 11 games get the reply of full screen, with VRR.").into(),
        Id::Plan if good => t.tx("Deixa o processador chegar à velocidade máxima.", "It lets the processor reach its top speed.").into(),
        Id::Plan => t.tx("O plano atual economiza energia e segura o processador.", "The current plan saves power and holds the processor back.").into(),
        Id::Bios => {
            let y = s.bios_age(chrono::Local::now().date_naive()).unwrap_or(0.0);
            let v = &s.facts.firmware.bios_version;
            if good {
                t.tx("Versão {v}, com menos de dois anos.", "Version {v}, less than two years old.").replace("{v}", v)
            } else {
                t.tx("Versão {v}, de {n} anos atrás. Uma nova costuma melhorar a memória e a estabilidade; veja no site da placa-mãe se vale a pena.", "Version {v}, {n} years old. A new one often improves memory and stability; see on the site of the motherboard if it is worth it.").replace("{v}", v).replace("{n}", &t.num(y, 0))
            }
        }
    }
}
/// How much it usually gives.
fn gain(t: &I18n, i: Id) -> (&'static str, Color32) {
    match i {
        Id::Memory | Id::Channel | Id::Cable | Id::Refresh => (t.tx("ganho grande", "large gain"), P.ok),
        Id::Rebar | Id::Isolation | Id::Plan => (t.tx("ganho médio", "medium gain"), P.lime),
        _ => (t.tx("ganho pequeno", "small gain"), P.soft),
    }
}

fn limit(t: &I18n, l: Limit) -> (&'static str, Color32, &'static str, &'static str) {
    match l {
        Limit::Card => ("Gpu", part::gpu(), t.tx("A placa de vídeo deu tudo", "The graphics card gave everything"), t.tx("É o normal com gráficos altos. Para mais FPS: DLSS ou FSR, sombras e resolução menores, ou o overclock da placa.", "This is normal with high graphics. For more FPS: DLSS or FSR, lower shadows and resolution, or the overclock of the card.")),
        Limit::Processor => ("Cpu", part::cpu(), t.tx("O processador segurou a placa", "The processor held the card back"), t.tx("Baixar a resolução não ajuda. O que ajuda: memória com XMP ou EXPO, menos distância de visão e multidão, e menos programas abertos.", "A lower resolution does not help. What helps: memory with XMP or EXPO, less view distance and crowds, and fewer open programs.")),
        Limit::Heat => ("Thermometer", P.bad, t.tx("O calor fez o PC desacelerar", "Heat slowed the PC down"), t.tx("Limpe os filtros, melhore a ventilação ou use um clock máximo menor na placa antes de pensar em overclock.", "Clean the filters, improve the airflow or use a lower top clock on the card before thinking of overclock.")),
        Limit::Vram => ("Gpu", P.warn, t.tx("A memória da placa encheu", "The memory of the card filled up"), t.tx("Isso causa engasgos. Baixe a qualidade das texturas: quase não muda a imagem e resolve.", "This causes stutters. Lower the texture quality: it hardly changes the picture and solves it.")),
        Limit::Ram => ("MemoryStick", P.warn, t.tx("A memória do PC encheu", "The memory of the PC filled up"), t.tx("Feche navegadores antes de jogar ou ligue o otimizador do Tempo real, que faz isso por você.", "Close browsers before playing or turn on the optimizer in Real-time, which does it for you.")),
        Limit::Nothing => ("Gauge", P.ok, t.tx("Nada segurou o jogo", "Nothing held the game back"), t.tx("Um limite de FPS, o V-Sync ou o próprio jogo pararam antes da placa e do processador.", "An FPS limit, V-Sync or the game itself stopped before the card and the processor.")),
    }
}

/// More than the card was sold to do.
fn is_overclock(t: &Tune, c: &Card) -> bool {
    t.core > 0 || t.memory > 0 || t.power.zip(c.power).is_some_and(|(w, p)| w > p.normal)
}
/// What DarkHub suggests for this card.
fn offer(l: &Limits, c: &Card, s: Setup) -> Tune {
    let half = |a: i32, b: i32| (a + b) / 10 * 5;
    let power = c.power.filter(|p| p.max > p.normal).map(|p| p.max);
    match s {
        Setup::Light => Tune { core: l.core_start / 10 * 5, memory: l.memory_start / 10 * 5, power: None, cap: None },
        Setup::Most => Tune { core: l.core_most, memory: l.memory_most, power, cap: None },
        // more power only pays off on a cool card: it is not where to start
        Setup::Ideal => Tune { core: l.core_start, memory: l.memory_start, power: None, cap: None },
        // half-way to the daily limit: few cards take the limit itself
        Setup::More => Tune { core: half(l.core_start, l.core_most), memory: half(l.memory_start, l.memory_most), power, cap: None },
        // the driver's top is far over the clock of a game: 85% of it is a little under that one
        Setup::Less => Tune { core: l.core_start, memory: 0, power: None, cap: (c.top > 0).then_some(c.top * 17 / 20) },
    }
}
/// "+100 MHz" of the core, and so on: only what changes.
fn values(t: &I18n, x: &Tune) -> Vec<(String, String)> {
    let mut l = vec![];
    if x.core != 0 { l.push((t.tx("Núcleo", "Core").into(), format!("{:+} MHz", x.core))) }
    if x.memory != 0 { l.push((t.tx("Memória", "Memory").into(), format!("{:+} MHz", x.memory))) }
    if let Some(w) = x.power { l.push((t.tx("Energia", "Power").into(), format!("{w} W"))) }
    if let Some(m) = x.cap { l.push((t.tx("Clock até", "Clock up to").into(), format!("{m} MHz"))) }
    l
}
fn on_one_line(l: &[(String, String)]) -> String {
    l.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join("  ·  ")
}
/// The best there is for the part that is in this PC, with the word overclock on it.
fn best(ui: &mut Ui, t: &I18n, icon: &'static str, tint: Color32, kind: (&str, Color32), title: &str, l: &[(String, String)], note: &str, more: impl FnOnce(&mut Ui)) {
    ui::card(ui, |ui| {
        ui.horizontal(|ui| {
            ui::glyph(ui, icon, tint, 46.0);
            ui.add_space(4.0);
            let wide = (ui.available_width() - 130.0).max(160.0);
            ui.allocate_ui(vec2(wide, 46.0), |ui| ui.vertical(|ui| {
                ui.set_width(wide);
                ui.spacing_mut().item_spacing.y = 2.0;
                small(ui, t.tx("Sugestão para o seu hardware", "Suggestion for your hardware"), P.soft);
                ui.add(Label::new(RichText::new(title).font(theme::display(18.0)).color(P.strong)).wrap());
            }));
            ui::at_right(ui, |ui| ui::badge(ui, kind.0, kind.1));
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 28.0;
            for (k, v) in l {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(RichText::new(k).size(11.5).color(P.muted));
                    ui.label(RichText::new(v).font(theme::mono(19.0)).color(P.strong));
                });
            }
        });
        ui.add_space(4.0);
        small(ui, note, P.soft);
        ui.add_space(4.0);
        ui.horizontal_wrapped(more);
    });
}

/// The lines of a table: what to change, where to start, where to stop, and why.
fn table(ui: &mut Ui, t: &I18n, l: &[Line]) {
    rows(ui, [t.tx("Ajuste", "Setting"), t.tx("Comece com", "Start with"), t.tx("Limite do dia a dia", "Everyday limit"), t.tx("Para que serve", "What for")], &l.iter().map(|x| [x.what, x.start, x.most, x.why].map(|s| tx(t, s))).collect::<Vec<_>>());
}
fn rows(ui: &mut Ui, head: [&str; 4], l: &[[&str; 4]]) {
    ui::card(ui, |ui| {
        let wide = ui.available_width() - 48.0;
        let narrow = wide < 620.0;
        let share: &[f32] = if narrow { &[0.40, 0.30, 0.30] } else { &[0.21, 0.17, 0.19, 0.43] };
        let line = |ui: &mut Ui, cells: [RichText; 4]| {
            let mut last = None;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                for (n, c) in cells.into_iter().enumerate() {
                    match share.get(n) {
                        Some(s) => _ = ui.allocate_ui(vec2(wide * s, 0.0), |ui| {
                            ui.set_width(wide * s);
                            ui.add(Label::new(c).wrap());
                        }),
                        None => last = Some(c),
                    }
                }
            });
            if let Some(c) = last {
                ui.add(Label::new(c).wrap());
            }
        };
        ui.spacing_mut().item_spacing.y = 6.0;
        let h = |s: &str| RichText::new(s).size(11.5).color(P.muted);
        line(ui, [h(head[0]), h(head[1]), h(head[2]), if narrow { h("") } else { h(head[3]) }]);
        for x in l {
            ui.separator();
            let num = |s: &str| RichText::new(s).font(theme::mono(12.5));
            line(ui, [RichText::new(x[0]).font(theme::medium(13.0)).color(P.text), num(x[1]).color(P.strong), num(x[2]).color(P.warn), RichText::new(x[3]).size(12.5).color(P.soft)]);
        }
    });
}
fn never(ui: &mut Ui, t: &I18n, l: &[[&'static str; 2]]) {
    for x in l {
        ui::notice(ui, P.warn, tx(t, *x));
    }
}
/// Numbered steps.
fn steps(ui: &mut Ui, t: &I18n, l: &[[&'static str; 2]]) {
    ui::card(ui, |ui| {
        for (n, x) in l.iter().enumerate() {
            ui.horizontal_top(|ui| {
                ui.add_sized(vec2(22.0, 18.0), Label::new(RichText::new((n + 1).to_string()).font(theme::mono(13.0)).color(ui::here(ui.ctx()).tint)));
                ui.add(Label::new(RichText::new(tx(t, *x)).size(13.0).color(P.text)).wrap());
            });
        }
    });
}

/// Off the screen: it lasts until the person answers.
fn put(ctx: &egui::Context, x: Tune) {
    let ctx = ctx.clone();
    std::thread::spawn(move || TUNER.attempt(x, || ctx.request_repaint()));
}

fn said(t: &I18n, l: &[(know::Say, know::Say)]) -> Vec<(String, String)> {
    l.iter().map(|x| (tx(t, x.0).to_string(), tx(t, x.1).to_string())).collect()
}
/// The word on the corner of a suggestion.
fn kind(t: &I18n, s: Setup) -> (&'static str, Color32) {
    match s { Setup::Less => ("UNDERVOLT", P.lime), Setup::Light => (t.tx("OVERCLOCK LEVE", "LIGHT OVERCLOCK"), P.ok), Setup::More => (t.tx("OVERCLOCK FORTE", "STRONG OVERCLOCK"), P.warn), Setup::Most => (t.tx("ENTUSIASTA", "ENTHUSIAST"), P.bad), Setup::Ideal => ("OVERCLOCK", P.warn) }
}
fn risk(t: &I18n) -> String {
    t.tx("Entendo que isto é um overclock: pode travar o PC, esquentar mais e afetar a garantia.", "I understand that this is an overclock: it can crash the PC, run hotter and affect the warranty.").into()
}
fn for_card(t: &I18n, c: &Card, x: Tune, temp: Option<f32>) -> Agree {
    let now = temp.map_or("--".into(), |v| format!("{v:.0} °C"));
    let checks = vec![
        t.tx("Minha placa é a {n}, e a fonte e os cabos dão conta dela.", "My card is the {n}, and the power supply and cables are enough for it.").replace("{n}", fps::short(&c.name)),
        t.tx("Jogando, ela fica abaixo de 80 °C. Agora está em {v}.", "In games it stays below 80 °C. Now it is at {v}.").replace("{v}", &now),
        risk(t),
        t.tx("Sei que tenho 20 segundos para confirmar a imagem, e que reiniciar o PC volta ao padrão.", "I know that I have 20 seconds to confirm the picture, and that restarting the PC brings the standard back.").into(),
    ];
    Agree { todo: Todo::Card(x), values: on_one_line(&values(t, &x)), checks: checks.into_iter().map(|c| (c, false)).collect() }
}
/// The setting of the BIOS tab where the suggestion is made; `None` when this PC has none of them there.
fn setting_of(s: &Scan, l: &[(know::Say, know::Say)], memory: bool) -> Option<&'static str> {
    let has: Vec<_> = bios::settings(bios::platform(&s.facts.firmware, &s.cpu), s).map(|x| x.0.id).collect();
    l.iter().filter_map(|x| match x.0[1] {
        "Curve Optimizer" => Some("curve_optimizer"),
        "Undervolt" => Some("intel_undervolt"),
        "Boost Clock Override" | "PBO limits (PPT, TDC, EDC)" | "Power of the 65 W models" => Some("pbo"),
        "Power limit (PL1 / PL2)" => Some("intel_power_limits"),
        _ => None,
    }).chain(memory.then_some("xmp_expo")).find(|x| has.contains(x))
}
/// `what`: the part, as the person should recognise it.
fn for_bios(t: &I18n, setting: &'static str, l: &[(String, String)], what: &str, memory: bool) -> Agree {
    let own = if memory { t.tx("Fiz backup do que importa: memória instável corrompe arquivos.", "I backed up what matters: unstable memory corrupts files.") } else { t.tx("No teste do processador, ele não chega ao limite de temperatura desta tela.", "In the processor test, it does not reach the temperature limit of this page.") };
    let checks = vec![
        t.tx("Minhas peças são estas: {n}.", "These are my parts: {n}.").replace("{n}", what),
        own.into(),
        t.tx("Anotei os valores atuais da BIOS e sei limpar a CMOS se o PC não ligar.", "I wrote down the current values of the BIOS and know how to clear the CMOS if the PC does not start.").into(),
        risk(t),
    ];
    Agree { todo: Todo::Bios(setting), values: on_one_line(l), checks: checks.into_iter().map(|c| (c, false)).collect() }
}

/// What to do with the memory that is in this PC, and in which speed.
fn memory_goal(s: &Scan) -> Option<(know::Goal, String)> {
    let m: Vec<_> = s.modules().collect();
    let (now, sold) = s.memory()?;
    let kind = m.first()?.kind.split_whitespace().next()?.to_string();
    let goal = match know::goal(know::memory(&kind, &s.cpu)?, now, sold, m.len(), m.windows(2).any(|w| w[0].part != w[1].part)) {
        // hardly any laptop lets the memory go over its kit
        know::Goal::Beyond(_) if s.laptop => know::Goal::Done,
        g => g,
    };
    Some((goal, kind))
}

impl Page {
    fn read(&mut self, ctx: &egui::Context) {
        self.look.start(ctx, || {
            TUNER.read();
            fps::scan()
        });
    }
    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(r) = self.look.poll() {
            self.scan = r.ok().or(self.scan.take()).or(Some(Scan::default()));
        }
        if let Some(r) = self.asking.poll() {
            self.spd = Some(r.unwrap_or(Err(dies::Why::Silent)));
            self.cl = None;
        }
        if let Some(r) = self.fixing.poll() {
            for (i, r) in r.unwrap_or_default() {
                match r {
                    Ok(later) => self.after |= later,
                    Err(e) => self.failed.push((i, e)),
                }
            }
            self.read(ctx);
        }
        if let Some(r) = self.restart.poll() {
            self.refused = Some(match r { Ok(Ok(())) => return, Ok(Err(e)) => e, Err(()) => String::new() });
        }
        if self.scan.is_none() && !self.look.running() {
            self.read(ctx);
        }
    }
    fn fix(&mut self, ctx: &egui::Context, l: Vec<Id>) {
        self.failed.clear();
        self.fixing.start(ctx, move || l.into_iter().map(|i| (i, fps::fix(engine(), i))).collect());
    }

    // ------------------------------------------------------------ overview

    fn overview(&mut self, ui: &mut Ui, cx: &mut Cx, s: &Scan) {
        let t = cx.t;
        let known: Vec<(Id, Is)> = fps::ALL.into_iter().map(|i| (i, s.is(i))).filter(|x| x.1 != Is::Absent).collect();
        let good = known.iter().filter(|x| x.1 == Is::Good).count();
        let could: Vec<Id> = known.iter().filter(|x| x.1 == Is::Could).map(|x| x.0).collect();
        let fix = s.fixable();
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                let share = good as f32 / known.len().max(1) as f32;
                ui::ring(ui, 84.0, Some(share), if could.is_empty() { P.ok } else { P.warn }, t.tx("Pontos certos", "Points in order"), &format!("{good}/{}", known.len()));
                ui.add_space(10.0);
                let wide = (ui.available_width() - if fix.is_empty() { 0.0 } else { 230.0 }).max(180.0);
                ui.allocate_ui(vec2(wide, 84.0), |ui| ui.vertical(|ui| {
                    ui.set_width(wide);
                    ui.add_space(12.0);
                    let title = match could.len() {
                        0 => t.tx("Este PC já dá tudo o que pode", "This PC already gives all it can").to_string(),
                        1 => t.tx("Uma coisa ainda segura o FPS", "One thing still holds the FPS back").into(),
                        n => t.tx("{n} coisas ainda seguram o FPS", "{n} things still hold the FPS back").replace("{n}", &n.to_string()),
                    };
                    ui.label(RichText::new(title).font(theme::display(18.0)).color(P.strong));
                    small(ui, t.tx("O que o Windows, a BIOS e as peças dizem agora, sem adivinhar.", "What Windows, the BIOS and the parts say now, with no guessing."), P.soft);
                }));
                if !fix.is_empty() {
                    ui::at_right(ui, |ui| {
                        let label = t.tx("Ligar {n} no Windows", "Turn on {n} in Windows").replace("{n}", &fix.len().to_string());
                        if ui::go(ui, "Zap", &label, !self.fixing.running()).on_hover_text(t.tx("Cada um pode ser desfeito no Otimizador, em Alterados.", "Each one can be undone in the Optimizer, under Changed.")).clicked() {
                            self.fix(ui.ctx(), fix.clone());
                        }
                    });
                }
            });
        });
        for (i, e) in &self.failed {
            ui::notice(ui, P.bad, &format!("{}: {}", tx(t, about(*i).1), dh_optimizer::reason(t, e)));
        }
        if self.after {
            ui::notice(ui, P.soft, t.tx("Reinicie o PC para o agendamento pela placa de vídeo valer.", "Restart the PC for GPU scheduling to count."));
        }
        self.last_game(ui, t);
        let open: Vec<Id> = known.iter().filter(|x| x.1 != Is::Good).map(|x| x.0).collect();
        if !open.is_empty() {
            ui::section(ui, t.tx("O que ganhar", "What to gain"));
            ui::card(ui, |ui| for (n, i) in open.iter().enumerate() {
                if n > 0 {
                    ui.separator();
                }
                self.check(ui, cx, s, *i, &fix);
            });
        }
        let done: Vec<Id> = known.iter().filter(|x| x.1 == Is::Good).map(|x| x.0).collect();
        if !done.is_empty() {
            ui::fold(t.tx("Já está certo ({n})", "Already right ({n})").replace("{n}", &done.len().to_string())).id_salt("done").default_open(open.is_empty()).show(ui, |ui| for i in done {
                let (icon, name) = about(i);
                ui::setting(ui, icon, tx(t, name), &says(t, s, i), |ui| ui::icon(ui, "Check", 16.0, P.ok));
            });
        }
        ui::section(ui, t.tx("Ir além", "Go further"));
        let l = [
            ("Flame", "Ultra Low Latency", t.tx("Menos atraso enquanto joga; volta tudo ao sair", "Less delay while you play; all goes back after"), "ultra-latency", ""),
            ("Expand", "Upscale", t.tx("DLSS, FSR e XeSS nos jogos que você tem", "DLSS, FSR and XeSS in the games you have"), "optiscaler", ""),
            ("Scale", t.tx("Antes e depois", "Before and after"), t.tx("Mede se o ajuste valeu mesmo", "Measures if the tweak was really worth it"), "benchmark", ""),
            ("ShieldCheck", t.tx("Tempo real", "Real-time"), t.tx("Segura programas de fundo durante o jogo", "Holds background programs back during the game"), "realtime", "optimizer"),
        ];
        let tint = ui::here(ui.ctx()).tint;
        ui::grid(ui, 240.0, l.len(), |ui, n| if ui::tile(ui, l[n].0, tint, l[n].1, l[n].2, None).clicked() {
            nav::go_to(cx, l[n].3, l[n].4);
        });
    }
    fn check(&mut self, ui: &mut Ui, cx: &mut Cx, s: &Scan, i: Id, fix: &[Id]) {
        let t = cx.t;
        let (icon, name) = about(i);
        let busy = self.fixing.running();
        ui::setting(ui, icon, tx(t, name), &says(t, s, i), |ui| {
            let to_bios = |me: &mut Self, id| (me.tab, me.open) = (Tab::Bios, Some(id));
            if fix.contains(&i) {
                if ui::act(ui, "Zap", t.tx("Ligar", "Turn on"), !busy).clicked() {
                    self.fix(ui.ctx(), vec![i]);
                }
            } else {
                match i {
                    Id::Memory | Id::Rebar | Id::Bios => if ui::act(ui, "Chip", t.tx("Ver na BIOS", "See in the BIOS"), true).clicked() {
                        to_bios(self, match i { Id::Memory => "xmp_expo", Id::Rebar => "resizable_bar", _ => "bios_update" });
                    },
                    Id::Refresh => if ui::act(ui, "Monitor", t.tx("Abrir Tela", "Open Display"), true).clicked() {
                        nav::go_to(cx, "display", "");
                    },
                    Id::Isolation => if ui::act(ui, "Zap", t.tx("Ver no Otimizador", "See in the Optimizer"), true).clicked() {
                        nav::go_to(cx, "optimizer", "tweak:disableVBS");
                    },
                    _ => {}
                }
            }
            let (word, color) = if s.is(i) == Is::Choice { (t.tx("você decide", "you decide"), P.warn) } else { gain(t, i) };
            ui::badge(ui, word, color);
        });
    }
    fn last_game(&self, ui: &mut Ui, t: &I18n) {
        ui::section(ui, t.tx("O que segurou o último jogo", "What held the last game back"));
        let Some(r) = fps::last() else {
            return ui::card(ui, |ui| ui.horizontal(|ui| {
                ui::glyph(ui, "Gamepad2", P.muted, 34.0);
                small(ui, t.tx("Jogue pelo menos dois minutos em tela cheia com o DarkHub aberto. Depois, aqui aparece se foi a placa, o processador, a memória ou o calor.", "Play at least two minutes in full screen with DarkHub open. Then this says whether it was the card, the processor, the memory or the heat."), P.soft);
            }).inner);
        };
        let (icon, tint, title, what) = limit(t, r.verdict());
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui::glyph(ui, icon, tint, 42.0);
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(RichText::new(title).font(theme::medium(15.0)).color(P.strong));
                    small(ui, what, P.soft);
                });
            });
            ui.add_space(4.0);
            let l = [(r.card, part::gpu(), t.tx("Placa no máximo", "Card at its most")), (r.core, part::cpu(), t.tx("Esperando o processador", "Waiting for the processor")), (r.free, P.line_strong, t.tx("Sobrando", "To spare"))];
            let (bar, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 12.0), Sense::hover());
            let told = l.iter().map(|x| format!("{}: {}", x.2, fps::percent(t, r.share(x.0)))).collect::<Vec<_>>().join(", ");
            resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, told.as_str()));
            let mut x = bar.left();
            for (n, color, _) in l {
                let w = bar.width() * r.share(n);
                if w >= 1.0 {
                    ui.painter().rect_filled(egui::Rect::from_min_size(egui::pos2(x, bar.top()), vec2((w - 2.0).max(1.0), bar.height())), 3.0, color);
                }
                x += w;
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (n, color, name) in l {
                    let (d, _) = ui.allocate_exact_size(vec2(9.0, 9.0), Sense::hover());
                    ui.painter().circle_filled(d.center(), 4.0, color);
                    ui.label(RichText::new(format!("{name} {}", fps::percent(t, r.share(n)))).size(12.0).color(P.soft));
                    ui.add_space(10.0);
                }
            });
            let mut more = vec![r.game.clone(), format!("{} min", (r.secs / 60).max(1))];
            more.extend(r.hottest.map(|h| format!("{} {h:.0} °C", t.tx("placa até", "card up to"))));
            if r.share(r.power) >= 0.3 {
                more.push(t.tx("segurada pelo limite de energia", "held by its power limit").into());
            }
            ui.label(RichText::new(more.join("  ·  ")).size(12.0).color(P.muted));
        });
    }

    // ------------------------------------------------------------ graphics card

    fn card(&mut self, ui: &mut Ui, cx: &mut Cx, s: &Scan) {
        let t = cx.t;
        let Some(v) = s.card() else {
            return ui::empty(ui, "Gpu", t.tx("Sem placa de vídeo dedicada", "No dedicated graphics card"), t.tx("O vídeo deste PC fica dentro do processador e usa a memória do PC. O que mais ajuda aqui é a memória rápida e em dois canais.", "The graphics of this PC are inside the processor and use the memory of the PC. What helps the most here is fast memory in two channels."), |ui| if ui::go(ui, "MemoryStick", t.tx("Ver a memória", "See the memory"), true).clicked() {
                self.tab = Tab::Memory;
            });
        };
        let family = know::card(&v.name, s.laptop);
        if v.maker == Maker::Nvidia {
            self.tuner(ui, cx, family);
        } else {
            let where_ = if v.maker == Maker::Amd { t.tx("Na Radeon, os ajustes ficam no programa da AMD: AMD Software, Desempenho, Ajuste, Personalizado. Use os números da tabela.", "On a Radeon, the settings are in AMD's program: AMD Software, Performance, Tuning, Custom. Use the numbers of the table.") } else { t.tx("Na Arc, os ajustes ficam no programa da Intel: Intel Graphics Software, Desempenho. Use os números da tabela.", "On an Arc, the settings are in Intel's program: Intel Graphics Software, Performance. Use the numbers of the table.") };
            match family {
                Some(f) => {
                    let now = self.choose(ui, t, Tab::Card, |s| !know::setup(f, s).is_empty());
                    let l = said(t, &know::setup(f, now));
                    let exe = std::path::Path::new(if v.maker == Maker::Amd { r"C:\Program Files\AMD\CNext\CNext\RadeonSoftware.exe" } else { r"C:\Program Files\Intel\Intel Graphics Software\IntelGraphicsSoftware.exe" });
                    best(ui, t, "Rocket", part::gpu(), kind(t, now), fps::short(&v.name), &l, &format!("{where_} {}", tx(t, RISK)), |ui| if exe.exists() && ui::go(ui, "ExternalLink", t.tx("Abrir o programa da placa", "Open the program of the card"), true).clicked() {
                        sys::open_path(exe);
                    });
                }
                None => ui::notice(ui, P.soft, where_),
            }
        }
        ui::section(ui, &t.tx("Números da {n}", "Numbers of the {n}").replace("{n}", family.map_or(fps::short(&v.name), |f| tx(t, f.name))));
        match family {
            Some(f) => {
                for x in f.can {
                    ui::notice(ui, P.soft, tx(t, *x));
                }
                table(ui, t, f.lines);
                never(ui, t, f.never);
            }
            None => ui::notice(ui, P.soft, t.tx("O DarkHub ainda não tem números conferidos para esta placa. Suba de 15 em 15 MHz e teste a cada passo.", "DarkHub has no checked numbers for this card yet. Go up 15 MHz at a time and test at each step.")),
        }
        ui::section(ui, t.tx("Como subir sem errar", "How to go up safely"));
        steps(ui, t, know::CARD_STEPS);
    }
    fn tuner(&mut self, ui: &mut Ui, cx: &mut Cx, family: Option<&'static Family>) {
        let t = cx.t;
        let view = TUNER.view();
        let snap = cx.sensors.snapshot();
        let g = snap.main_gpu().cloned().unwrap_or_default();
        let or = |v: Option<f32>, unit: &str| v.map_or("--".to_string(), |v| format!("{v:.0} {unit}"));
        let share = |a: Option<f32>, b: Option<f32>| a.zip(b).map(|(a, b)| a / b.max(1.0));
        let l = [
            ("Gauge", t.tx("Clock do núcleo", "Core clock"), or(g.clock, "MHz"), String::new(), None, false),
            ("MemoryStick", t.tx("Clock da memória", "Memory clock"), or(g.mem_clock, "MHz"), String::new(), None, false),
            ("Thermometer", t.tx("Temperatura", "Temperature"), or(g.temp, "°C"), g.warm.map_or(String::new(), |w| format!("{} {w:.0} °C", t.tx("limite", "limit"))), share(g.temp, g.warm), true),
            ("Zap", t.tx("Energia", "Power"), or(g.power, "W"), g.power_limit.map_or(String::new(), |w| format!("{} {w:.0} W", t.tx("de", "of"))), share(g.power, g.power_limit), false),
        ];
        ui::grid(ui, 190.0, l.len(), |ui, n| {
            let (icon, label, value, detail, level, alarm) = &l[n];
            ui::metric(ui, Metric { icon, tint: part::gpu(), label, value, detail, level: *level, alarm: *alarm, link: false });
        });
        let card = match &view.card {
            None => return drop(ui::skeleton(ui, vec2(ui.available_width(), 180.0))),
            Some(Err(No::NoDriver)) => return ui::notice(ui, P.warn, t.tx("O driver da NVIDIA não respondeu. Atualize-o na Central de drivers para ajustar os clocks por aqui.", "The NVIDIA driver did not answer. Update it in the Driver center to change the clocks from here.")),
            Some(Err(_)) => return ui::notice(ui, P.warn, t.tx("O driver desta placa não deixa mudar os clocks por aqui. Use a tabela com o programa do fabricante.", "The driver of this card does not let the clocks be changed from here. Use the table with the program of the maker.")),
            Some(Ok(c)) => c.clone(),
        };
        if let Some(e) = &view.error {
            let why = match e { No::Refused(s) => s.clone(), _ => t.tx("esta placa não tem esse controle", "this card does not have this control").into() };
            ui::notice(ui, P.bad, &format!("{} {why}.", t.tx("O driver recusou, e nada mudou:", "The driver refused, and nothing changed:")));
        }
        if view.distrust {
            ui::notice(ui, P.warn, t.tx("O PC desligou ou travou no minuto em que o ajuste foi aplicado ao abrir. Ele não é mais aplicado sozinho: tente números menores.", "The PC turned off or froze in the minute the tune was applied at opening. It is no longer applied by itself: try lower numbers."));
        }
        if let State::Asking(_, until) = view.state {
            return self.question(ui, t, until);
        }
        let busy = view.state == State::Working;
        let limits = family.and_then(|f| f.tune);
        if let Some(l) = &limits {
            self.suggest(ui, t, &card, l, busy, g.temp);
        }
        let mut tune = self.tune.unwrap_or(card.now);
        let by_hand = tune != card.now || limits.is_none();
        ui::fold(t.tx("Ajustar à mão", "Tune by hand")).id_salt("by-hand").default_open(by_hand).open(std::mem::take(&mut self.by_hand).then_some(true)).show(ui, |ui| ui::card(ui, |ui| {
            ui.add_enabled_ui(!busy, |ui| {
                let slider = |ui: &mut Ui, v: &mut i32, r: std::ops::RangeInclusive<i32>, unit: &str| {
                    let unit = unit.to_string();
                    ui.add(egui::Slider::new(v, r).step_by(5.0).custom_formatter(move |v, _| format!("{v:+.0} {unit}")));
                };
                // no further than where cards of this family go, whatever the driver takes
                if let Some((lo, hi)) = card.core {
                    let most = limits.map_or(150, |l| l.core_most);
                    ui::setting(ui, "Gauge", t.tx("Núcleo", "Core"), t.tx("Soma ao clock em qualquer carga. É o que mais dá FPS.", "Adds to the clock at any load. It gives the most FPS."), |ui| slider(ui, &mut tune.core, lo.max(-300)..=hi.min(most), "MHz"));
                }
                if let Some((lo, hi)) = card.memory {
                    let most = limits.map_or(500, |l| l.memory_most);
                    ui.separator();
                    ui::setting(ui, "MemoryStick", t.tx("Memória", "Memory"), t.tx("Ajuda em resolução alta. Demais, o FPS cai sem travar: meça a cada passo.", "Helps at high resolution. Too much, and the FPS drops with no crash: measure at each step."), |ui| slider(ui, &mut tune.memory, lo.max(-500)..=hi.min(most), "MHz"));
                }
                if let Some(p) = card.power {
                    let mut w = tune.power.unwrap_or(p.normal) as i32;
                    ui.separator();
                    let help = if p.max > p.normal { t.tx("Mais energia deixa o clock alto por mais tempo, com mais calor.", "More power keeps the clock high for longer, with more heat.") } else { t.tx("Esta placa já sai no máximo; menos energia esfria com pouca perda.", "This card already comes at its most; less power cools it with little loss.") };
                    ui::setting(ui, "Zap", t.tx("Limite de energia", "Power limit"), help, |ui| ui.add(egui::Slider::new(&mut w, p.min as i32..=p.max as i32).suffix(" W")));
                    tune.power = Some(w as u32).filter(|w| *w != p.normal);
                }
                if card.top > 0 {
                    let top = card.top as i32;
                    let mut m = tune.cap.map_or(top, |m| m as i32);
                    ui.separator();
                    ui::setting(ui, "Snowflake", t.tx("Clock máximo", "Top clock"), t.tx("Com o núcleo em mais, mantém o FPS com menos tensão, calor e barulho: um undervolt.", "With the core raised, it keeps the FPS with less voltage, heat and noise: an undervolt."), |ui| {
                        let none = t.tx("sem limite", "no limit");
                        ui.add(egui::Slider::new(&mut m, top / 2..=top).step_by(15.0).custom_formatter(move |v, _| if v as i32 >= top { none.into() } else { format!("{v:.0} MHz") }))
                    });
                    tune.cap = (m < top).then_some(m as u32);
                }
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if ui::go(ui, "Check", t.tx("Aplicar", "Apply"), !busy && tune != card.now).clicked() {
                    if is_overclock(&tune, &card) {
                        self.agree = Some(for_card(t, &card, tune, g.temp));
                    } else {
                        put(ui.ctx(), tune);
                        self.tune = None;
                        self.asked = true;
                    }
                }
                if ui::act(ui, "RotateCcw", t.tx("Voltar ao normal", "Back to normal"), !busy && !(tune.is_normal() && card.now.is_normal())).clicked() {
                    tune = Tune::default();
                    if !card.now.is_normal() {
                        put(ui.ctx(), Tune::default());
                    }
                }
                if busy {
                    ui::spinner(ui);
                }
            });
            self.tune = (!self.asked && tune != card.now).then_some(tune);
            self.asked = false;
            ui.add_space(2.0);
            small(ui, t.tx("Nada disto fica gravado na placa: reiniciar o PC sempre volta ao normal. O DarkHub não mexe na tensão nem nas ventoinhas. Overclock pode travar jogos e, em algumas marcas, afetar a garantia.", "None of this is written to the card: restarting the PC always brings the normal back. DarkHub touches neither the voltage nor the fans. Overclocking can crash games and, with some makers, affect the warranty."), P.muted);
        }));
        if !card.now.is_normal() {
            ui::card(ui, |ui| {
                let mut on = view.always;
                ui::setting(ui, "Power", t.tx("Aplicar ao abrir o DarkHub", "Apply when DarkHub opens"), t.tx("Só depois de testar bem. Se o PC cair no primeiro minuto, ele não aplica de novo.", "Only after testing well. If the PC dies in the first minute, it does not apply again."), |ui| if ui::switch(ui, &mut on, t.tx("Aplicar ao abrir o DarkHub", "Apply when DarkHub opens")).clicked() {
                    TUNER.set_always(on);
                });
                ui.separator();
                ui::setting(ui, "Activity", t.tx("Testar a estabilidade", "Test the stability"), t.tx("A cena 3D do DarkHub por alguns minutos. Travou ou piscou: volte um passo.", "DarkHub's 3D scene for some minutes. A crash or a flicker: go back one step."), |ui| if ui::act(ui, "Gpu", t.tx("Abrir o teste", "Open the test"), true).clicked() {
                    nav::go_to(cx, "gpubench", "stress");
                });
            });
        }
    }
    /// The kinds of suggestion that this part has, as tabs.
    fn choose(&mut self, ui: &mut Ui, t: &I18n, tab: Tab, has: impl Fn(Setup) -> bool) -> Setup {
        let l: Vec<_> = [
            (Setup::Light, "Leaf", t.tx("Leve", "Light")),
            (Setup::Ideal, "Rocket", "Ideal"),
            (Setup::More, "Flame", t.tx("Forte", "Strong")),
            (Setup::Most, if tab == Tab::Memory { "Timer" } else { "Zap" }, if tab == Tab::Memory { t.tx("Entusiasta: CL e timings", "Enthusiast: CL and timings") } else { t.tx("Entusiasta", "Enthusiast") }),
            (Setup::Less, "Snowflake", "Undervolt"),
        ].into_iter().filter(|x| has(x.0)).collect();
        if !l.iter().any(|x| x.0 == self.setup) {
            // the usual one, or the first there is
            self.setup = l.iter().find(|x| x.0 == Setup::Ideal).or(l.first()).map_or(Setup::Ideal, |x| x.0);
        }
        let mut now = self.setup;
        if l.len() > 1 {
            ui::tabs_with(ui, &mut now, &l);
        }
        std::mem::replace(&mut self.setup, now)
    }
    fn suggest(&mut self, ui: &mut Ui, t: &I18n, card: &Card, l: &Limits, busy: bool, temp: Option<f32>) {
        let now = self.choose(ui, t, Tab::Card, |s| s != Setup::Less || card.top > 0);
        let x = offer(l, card, now);
        let used = card.now == x;
        let note = match now {
            _ if used => t.tx("Em uso agora. Teste a estabilidade antes de ligar \"Aplicar ao abrir\".", "In use now. Test the stability before turning on \"Apply when DarkHub opens\"."),
            Setup::Light => t.tx("Metade do ponto de partida desta família: para sentir como é, com quase nada a perder.", "Half of the starting point of this family: to see what it is like, with hardly anything to lose."),
            Setup::Most => t.tx("Este é o teto do dia a dia, e poucas placas chegam lá. Parta do Forte e suba à mão: 15 MHz no núcleo ou 100 na memória por vez, com um teste a cada passo.", "This is the everyday ceiling, and few cards get there. Start from Strong and go up by hand: 15 MHz of core or 100 of memory at a time, with a test at each step."),
            Setup::Ideal => t.tx("O ponto de partida conferido para esta família de placas: ganha FPS com folga até o limite.", "The checked starting point for this family of cards: it gains FPS with room to the limit."),
            Setup::More => t.tx("A meio caminho do limite do dia a dia. Mais FPS, mas nem toda placa aguenta: teste antes de jogar valendo.", "Half-way to the everyday limit. More FPS, but not every card takes it: test before a match that counts."),
            Setup::Less => t.tx("Mais clock com a mesma tensão, sem o topo, que é o que mais esquenta: quase o mesmo FPS, com menos calor e barulho. Subir o núcleo também é overclock.", "More clock at the same voltage, without the top, which is what heats the most: almost the same FPS, with less heat and noise. Raising the core is an overclock too."),
        };
        best(ui, t, "Rocket", part::gpu(), kind(t, now), fps::short(&card.name), &values(t, &x), note, |ui| {
            if now == Setup::Most {
                if ui::go(ui, "Gauge", t.tx("Subir à mão", "Go up by hand"), !busy).clicked() {
                    self.tune = Some(offer(l, card, Setup::More));
                    self.by_hand = true;
                }
            } else if ui::go(ui, "Check", t.tx("Conferir e aplicar", "Check and apply"), !busy && !used).clicked() {
                self.agree = Some(for_card(t, card, x, temp));
            }
            if !card.now.is_normal() && ui::act(ui, "RotateCcw", t.tx("Voltar ao padrão", "Back to standard"), !busy).clicked() {
                put(ui.ctx(), Tune::default());
            }
        });
    }
    /// What it is, what changes and what the person must check on their own PC. Nothing goes on without all of it.
    fn confirm(&mut self, ui: &Ui, t: &I18n) {
        let Some(a) = &mut self.agree else { return };
        let m = ui::modal(ui.ctx(), egui::Id::unique("overclock")).show(ui.ctx(), |ui| {
            ui.set_width(460.0);
            ui::section(ui, t.tx("Isto serve para o seu PC?", "Does this suit your PC?"));
            ui.add(Label::new(RichText::new(&a.values).font(theme::mono(13.0)).color(P.strong)).wrap());
            small(ui, t.tx("É uma sugestão feita com o que o DarkHub leu das suas peças. Confira cada ponto antes:", "It is a suggestion made from what DarkHub read of your parts. Check each point first:"), P.soft);
            ui.add_space(4.0);
            for (text, on) in &mut a.checks {
                ui::check(ui, on, text.as_str());
            }
            ui.add_space(8.0);
            let ready = a.checks.iter().all(|c| c.1);
            let yes = match a.todo { Todo::Card(_) => t.tx("Fazer overclock", "Overclock"), Todo::Bios(_) => t.tx("Ver o caminho na BIOS", "See the path in the BIOS") };
            ui.horizontal(|ui| (ui::danger(ui, yes, ready).clicked(), ui::button(ui, t.tx("Cancelar", "Cancel"), true).clicked())).inner
        });
        let (yes, no) = m.inner;
        if yes {
            match self.agree.take().unwrap().todo {
                Todo::Card(x) => {
                    self.tune = None;
                    put(ui.ctx(), x);
                }
                Todo::Bios(setting) => (self.tab, self.open) = (Tab::Bios, Some(setting)),
            }
        } else if no || m.should_close() {
            self.agree = None;
        }
    }
    fn question(&mut self, ui: &mut Ui, t: &I18n, until: Instant) {
        let left = until.saturating_duration_since(Instant::now());
        ui::card(ui, |ui| ui.horizontal(|ui| {
            ui::ring(ui, 72.0, Some(left.as_secs_f32() / gpu_oc::WAIT.as_secs_f32()), P.warn, t.tx("Segundos para voltar", "Seconds to go back"), &left.as_secs().to_string());
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(t.tx("A imagem está normal?", "Is the picture fine?")).font(theme::display(17.0)).color(P.strong));
                small(ui, t.tx("Os números novos já valem. Sem resposta, os antigos voltam sozinhos.", "The new numbers are already on. Without an answer, the old ones come back by themselves."), P.soft);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui::go(ui, "Check", t.tx("Manter", "Keep"), true).clicked() {
                        TUNER.answer(true);
                    }
                    if ui::act(ui, "RotateCcw", t.tx("Voltar", "Go back"), true).clicked() {
                        TUNER.answer(false);
                    }
                });
            });
        }));
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    }

    // ------------------------------------------------------------ processor and memory

    fn processor(&mut self, ui: &mut Ui, cx: &mut Cx, s: &Scan) {
        let t = cx.t;
        let family = know::processor(&s.cpu);
        ui::card(ui, |ui| ui.horizontal(|ui| {
            ui::glyph(ui, "Cpu", part::cpu(), 46.0);
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(RichText::new(if s.cpu.is_empty() { "--" } else { &s.cpu }).font(theme::medium(15.0)).color(P.strong));
                small(ui, family.map_or(t.tx("Família sem números conferidos", "Family without checked numbers"), |f| tx(t, f.name)), P.soft);
            });
            ui::at_right(ui, |ui| if ui::act(ui, "Activity", t.tx("Testar o processador", "Test the processor"), true).clicked() {
                nav::go_to(cx, "monitor", "cpu");
            });
        }).inner);
        let Some(f) = family else {
            return ui::notice(ui, P.soft, t.tx("O DarkHub não tem uma tabela conferida para este processador, e números de outro podem fazer mal. A memória e o Resizable BAR, na aba BIOS, valem para todos.", "DarkHub has no checked table for this processor, and the numbers of another one can do harm. Memory and Resizable BAR, on the BIOS tab, are for all of them."));
        };
        let goal = memory_goal(s);
        let faster = matches!(goal, Some((know::Goal::Profile(_) | know::Goal::Beyond(_), _)));
        let now = self.choose(ui, t, Tab::Processor, |x| !know::setup(f, x).is_empty() || (faster && matches!(x, Setup::Light | Setup::Ideal)));
        let mut l = vec![];
        if let Some((know::Goal::Profile(v) | know::Goal::Beyond(v), kind)) = &goal && now != Setup::Less {
            l.push((t.tx("Memória", "Memory").to_string(), format!("{kind}-{v}")));
        }
        l.extend(said(t, &know::setup(f, now)));
        if l.is_empty() {
            ui::notice(ui, P.ok, if s.laptop { t.tx("Nada a mudar neste processador para jogos.", "Nothing to change on this processor for games.") } else { t.tx("Nada a mudar neste processador para jogos: o que mais rende nele é a memória, e ela já está no ponto.", "Nothing to change on this processor for games: what gives the most on it is the memory, and it is already right.") });
        } else {
            let memory = matches!(goal, Some((know::Goal::Profile(_) | know::Goal::Beyond(_), _))) && now != Setup::Less;
            let setting = setting_of(s, &know::setup(f, now), memory);
            let by_hand = if setting.is_some() { tx(t, BY_HAND) } else { t.tx("O DarkHub não tem o caminho para este PC. Procure o ajuste pelo nome na BIOS: muitos notebooks não o mostram.", "DarkHub does not have the path for this PC. Look for the setting by its name in the BIOS: many laptops do not show it.") };
            let note = match now {
                Setup::Light => t.tx("O primeiro passo: quase nada a perder, e já dá para medir a diferença.", "The first step: hardly anything to lose, and the difference can already be measured."),
                Setup::Most => t.tx("Estes são os tetos do dia a dia, não o começo: chegue um por vez, com um teste a cada passo. No Curve Optimizer, os melhores núcleos aguentam menos: ajuste por núcleo.", "These are the everyday ceilings, not the start: get there one at a time, with a test at each step. In Curve Optimizer, the best cores take less: set it per core."),
                Setup::Ideal => t.tx("O que mais rende em jogos com pouco a perder.", "What gives the most in games with little to lose."),
                Setup::More => t.tx("Clock e energia no limite do dia a dia desta família. Em jogos o ganho extra é pequeno, e o calor sobe.", "Clock and power at the everyday limit of this family. In games the extra gain is small, and the heat goes up."),
                Setup::Less => t.tx("Menos tensão: mais frio e silencioso, com o mesmo FPS ou um pouco mais. Vá de 5 em 5 até este valor.", "Less voltage: cooler and quieter, with the same FPS or a little more. Go in steps of 5 up to this value."),
            };
            best(ui, t, "Rocket", part::cpu(), kind(t, now), fps::short(&s.cpu), &l, &format!("{note} {by_hand}"), |ui| if let Some(x) = setting && ui::go(ui, "Check", t.tx("Conferir e fazer na BIOS", "Check and do it in the BIOS"), true).clicked() {
                self.agree = Some(for_bios(t, x, &l, &s.cpu, false));
            });
        }
        if !f.can.is_empty() {
            for x in f.can {
                ui::notice(ui, P.soft, tx(t, *x));
            }
        }
        never(ui, t, f.never);
        ui::section(ui, t.tx("Todos os números", "All the numbers"));
        table(ui, t, f.lines);
        ui::section(ui, t.tx("Como fazer", "How to do it"));
        steps(ui, t, know::CPU_STEPS);
        self.to_bios(ui, t);
    }
    fn memory(&mut self, ui: &mut Ui, cx: &mut Cx, s: &Scan) {
        let t = cx.t;
        let m: Vec<_> = s.modules().collect();
        if let Some((now, sold)) = s.memory() {
            let kind = m[0].kind.clone();
            let kit = m.iter().filter_map(|m| fps::kit(&m.part)).min_by_key(|k| k.0);
            let l = [
                ("Gauge", t.tx("Agora", "Now"), format!("{now} MT/s"), kind),
                ("Tag", t.tx("Vendida para", "Sold for"), format!("{} MT/s", sold), kit.and_then(|k| Some((k.0, k.1?))).map_or(String::new(), |(v, c)| if v.abs_diff(sold) > 50 { format!("{} {v} CL{c}", t.tx("perfil", "profile")) } else { format!("CL{c}") })),
                ("Zap", t.tx("Tensão", "Voltage"), m[0].volts.map_or("--".into(), |v| format!("{} V", t.num(f64::from(v), 2))), String::new()),
                ("Layers", t.tx("Módulos", "Modules"), m.len().to_string(), t.bytes(m.iter().map(|m| m.size).sum::<u64>() as f64)),
            ];
            ui::grid(ui, 190.0, l.len(), |ui, n| {
                let (icon, label, value, detail) = &l[n];
                ui::metric(ui, Metric { icon, tint: part::ram(), label, value, detail, level: None, alarm: false, link: false });
            });
            let (tone, text) = if now + 50 < sold {
                (P.warn, t.tx("O kit não está na velocidade dele. Antes de qualquer ajuste à mão, ligue o perfil pronto (XMP, DOCP ou EXPO) na BIOS.", "The kit is not at its own speed. Before any tweak by hand, turn the ready profile (XMP, DOCP or EXPO) on in the BIOS."))
            } else if now > sold + 50 {
                (P.soft, t.tx("A memória já passa da velocidade do kit: alguém fez overclock ou a placa-mãe subiu sozinha. Teste a estabilidade.", "The memory already runs over the speed of the kit: somebody overclocked it or the board raised it. Test the stability."))
            } else {
                (P.ok, t.tx("O kit já está na velocidade dele. Daqui para a frente é ajuste fino.", "The kit is already at its own speed. From here on it is fine tuning."))
            };
            ui::notice(ui, tone, text);
            let mixed = m.windows(2).any(|w| w[0].part != w[1].part);
            if mixed {
                ui::notice(ui, P.warn, t.tx("Há módulos de kits diferentes. Eles andam na velocidade do mais lento, e o overclock costuma parar antes.", "There are modules of different kits. They run at the speed of the slowest, and overclocking usually stops earlier."));
            }
        }
        let family = know::memory(m.first().map_or("", |m| &m.kind), &s.cpu);
        let Some(f) = family else {
            return ui::notice(ui, P.soft, t.tx("Esta memória é soldada ou de um tipo sem ajuste pelo usuário.", "This memory is soldered or of a kind that the user cannot tune."));
        };
        let own = format!("{} × {} {}", m.len(), t.bytes(m[0].size as f64), m.iter().map(|m| m.part.trim()).filter(|p| !p.is_empty()).collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>().join(", "));
        let goal = memory_goal(s);
        let ddr = goal.as_ref().map(|g| g.1.clone()).unwrap_or_default();
        let (ryzen, five) = (s.cpu.contains("Ryzen"), ddr == "DDR5");
        let line = |v: u32, volts: f64| {
            let mut l = vec![(t.tx("Velocidade", "Speed").to_string(), format!("{ddr}-{v}")), (t.tx("Tensão", "Voltage").to_string(), format!("{} V", t.num(volts, 2)))];
            if ddr == "DDR4" && ryzen {
                l.push(("FCLK".into(), format!("{:.0} MHz", (v as f32 / 66.667).round() * 33.3333)));
            }
            l
        };
        let first = match goal.as_ref().map(|g| g.0) {
            Some(know::Goal::Profile(v)) => Some((t.tx("O perfil do seu kit", "The profile of your kit"), vec![(t.tx("Velocidade", "Speed").to_string(), format!("{ddr}-{v}")), (t.tx("Onde", "Where").to_string(), "XMP / DOCP / EXPO".to_string())], t.tx("É um overclock já testado pelo fabricante do kit, e o primeiro a fazer.", "It is an overclock already tested by the maker of the kit, and the first one to do."), v)),
            Some(know::Goal::Beyond(v)) => Some((t.tx("Um passo acima do seu kit", "One step above your kit"), line(v, 1.35), t.tx("Passa do que o kit promete: pode não ligar de primeira e, se ficar instável, corrompe arquivos.", "It goes over what the kit promises: it may not start at first and, if unstable, it corrupts files."), v)),
            _ => None,
        };
        let list = timings::chips(five);
        let chip = list[self.chip.unwrap_or(self.found(s, five)).min(list.len() - 1)];
        let light = !s.laptop && ddr == "DDR4" && !matches!(goal, Some((know::Goal::Profile(_), _)));
        // four modules of DDR5 have nowhere to go
        let top = know::aim(f).filter(|a| !s.laptop && s.memory().is_some_and(|n| n.0 + 50 < *a) && first.as_ref().is_none_or(|x| x.3 + 50 < *a) && !(ddr == "DDR5" && m.len() > 2));
        let now = self.choose(ui, t, Tab::Memory, |x| match x { Setup::Light => light, Setup::Ideal => first.is_some(), Setup::More => top.is_some(), Setup::Most => !s.laptop && (five || ddr == "DDR4"), Setup::Less => false });
        let suggestion = match now {
            Setup::Light => s.memory().map(|n| (t.tx("Mais rápida na mesma velocidade", "Faster at the same speed"), vec![(t.tx("Velocidade", "Speed").to_string(), format!("{ddr}-{}", n.0)), ("tRRDS / tRRDL / tFAW".into(), "4 / 6 / 16".into()), ("tWR / tRTP".into(), "16 / 8".into())], t.tx("Só timings secundários, sem mais tensão nem velocidade: ganho bom e quase sem risco.", "Only secondary timings, with no more voltage or speed: a good gain with hardly any risk."))),
            Setup::Ideal => first.map(|x| (x.0, x.1, x.2)),
            Setup::More => top.map(|v| (t.tx("O ponto certo desta plataforma", "The sweet spot of this platform"), line(v, f64::from(chip.volts).min(1.40)), t.tx("Só depois de o passo ideal ficar estável. Muitos kits simples não chegam aqui.", "Only after the ideal step is stable. Many simple kits do not get here."))),
            Setup::Most | Setup::Less => None,
        };
        if let Some((title, l, note)) = suggestion {
            best(ui, t, "Rocket", part::ram(), kind(t, now), title, &l, &format!("{note} {}", tx(t, BY_HAND)), |ui| if ui::go(ui, "Check", t.tx("Conferir e fazer na BIOS", "Check and do it in the BIOS"), true).clicked() {
                self.agree = Some(for_bios(t, "xmp_expo", &l, &own, true));
            });
        }
        self.chips(ui, cx, s);
        if now == Setup::Most && !s.laptop && (five || ddr == "DDR4") {
            self.timings(ui, t, s, five, &own);
        } else {
            never(ui, t, f.never);
            ui::section(ui, &t.tx("Números de {n}", "Numbers of {n}").replace("{n}", tx(t, f.name)));
            table(ui, t, f.lines);
            ui::section(ui, t.tx("Como fazer", "How to do it"));
            steps(ui, t, know::RAM_STEPS);
        }
        ui.horizontal_wrapped(|ui| {
            if ui::act(ui, "MemoryStick", t.tx("Teste de memória do Windows", "Windows memory test"), true).on_hover_text(t.tx("O Windows pergunta se quer reiniciar agora ou na próxima vez.", "Windows asks whether to restart now or next time.")).clicked() {
                sys::open_path(&dh_optimizer::win::system32("mdsched.exe"));
            }
        });
        self.to_bios(ui, t);
    }
    /// The chip of each module, as far as it is known. The label goes for the ones that nothing else tells.
    fn dies(&self, s: &Scan) -> Vec<(String, Option<Die>)> {
        let read: &[Spd] = match &self.spd { Some(Ok(l)) => l, _ => &[] };
        let label = dies::of_label(&self.label);
        let l: Vec<_> = s.modules().collect();
        l.iter().enumerate().map(|(n, m)| {
            let five = m.kind.starts_with("DDR5");
            let nth = l[..n].iter().filter(|x| x.part.trim().eq_ignore_ascii_case(m.part.trim())).count();
            let die = dies::of(&m.part, m.size, five, dies::matching(&m.part, nth, read));
            let label = label.clone().filter(|_| dies::label_fits(&self.label, &m.part));
            let better = die.as_ref().is_none_or(|d| d.rev.is_empty() && label.as_ref().is_some_and(|l| l.maker == d.maker));
            (m.part.trim().to_string(), if better { label.or(die) } else { die })
        }).collect()
    }
    /// The line of `timings::chips` for the whole set: different chips get the careful one.
    fn found(&self, s: &Scan, five: bool) -> usize {
        let mut l = self.dies(s).into_iter().map(|d| dies::profile(d.1.as_ref(), five));
        let first = l.next().unwrap_or(0);
        if l.all(|x| x == first) { first } else { 0 }
    }
    fn ask(&mut self, ctx: &egui::Context) {
        self.asking.start(ctx, dies::read);
    }
    /// Which chip each module has, and how DarkHub knows.
    fn chips(&mut self, ui: &mut Ui, cx: &mut Cx, s: &Scan) {
        let t = cx.t;
        let five = s.modules().any(|m| m.kind.starts_with("DDR5"));
        if !five && !s.modules().any(|m| m.kind.starts_with("DDR4")) {
            return;
        }
        // the sensors already talk to the modules through the same driver
        if self.spd.is_none() && !self.asking.running() && cx.sensors.advanced.sample().is_some_and(|a| a.ring0) {
            self.ask(ui.ctx());
        }
        let mut groups: Vec<(String, Option<Die>, usize)> = vec![];
        for (part, die) in self.dies(s) {
            match groups.iter_mut().find(|g| g.0 == part && g.1 == die) {
                Some(g) => g.2 += 1,
                None => groups.push((part, die, 1)),
            }
        }
        let vague = groups.iter().any(|g| g.1.as_ref().is_none_or(|d| d.rev.is_empty()));
        // nothing to ask of a module that already said it all
        let unsure = vague || groups.iter().any(|g| g.1.as_ref().is_some_and(|d| d.sure == Sure::Likely));
        let ask = unsure && !matches!(self.spd, Some(Ok(_)));
        ui::section(ui, t.tx("Chips da memória", "Memory chips"));
        ui::card(ui, |ui| {
            for (n, (part, die, count)) in groups.iter().enumerate() {
                if n > 0 {
                    ui.separator();
                }
                let name = die.as_ref().map_or(t.tx("Chip não identificado", "Chip not identified").to_string(), |d| d.name(t));
                let part = if part.is_empty() { "--" } else { part };
                ui::setting(ui, "Chip", &name, &format!("{count} × {part}"), |ui| {
                    let (word, tone) = match die.as_ref().map(|d| d.sure) {
                        Some(Sure::Read) => (t.tx("lido do módulo", "read from the module"), P.ok),
                        Some(Sure::Code) => (t.tx("pelo código", "by the code"), P.ok),
                        Some(Sure::Likely) => (t.tx("provável", "likely"), P.warn),
                        None => ("--", P.muted),
                    };
                    ui::badge(ui, word, tone);
                });
            }
            if ask {
                ui.separator();
            }
            match &self.spd {
                _ if !ask => {}
                Some(Err(dies::Why::Driver)) => ui::setting(ui, "Search", t.tx("Ler dos módulos", "Read from the modules"), t.tx("Precisa do driver dos sensores (PawnIO). O Monitor instala, com o seu sim.", "It needs the driver of the sensors (PawnIO). Monitor installs it, with your yes."), |ui| if ui::act(ui, "ArrowRight", t.tx("Abrir o Monitor", "Open Monitor"), true).clicked() {
                    nav::go_to(cx, "monitor", "");
                }),
                r => {
                    let help = match r {
                        Some(Err(dies::Why::Admin)) => t.tx("Só funciona com o DarkHub aberto como administrador.", "It only works with DarkHub opened as administrator."),
                        Some(Err(_)) => t.tx("O controlador desta placa-mãe não respondeu. A etiqueta do módulo também diz qual é o chip.", "The controller of this motherboard did not answer. The label of the module also says which chip it is."),
                        _ => t.tx("Cada módulo guarda quem fez os chips dele. O DarkHub só lê, não grava nada.", "Each module keeps who made its chips. DarkHub only reads it and writes nothing."),
                    };
                    let busy = self.asking.running();
                    ui::setting(ui, "Search", t.tx("Ler dos módulos", "Read from the modules"), help, |ui| if busy {
                        ui::spinner(ui);
                    } else if ui::act(ui, "Search", t.tx("Ler", "Read"), true).clicked() {
                        self.ask(ui.ctx());
                    });
                }
            }
            if vague && !five {
                ui.separator();
                ui::setting(ui, "Tag", t.tx("Código da etiqueta", "Code on the label"), t.tx("Fica no próprio módulo. Corsair: ver4.31. G.Skill: 04213X8810B. Kingston: DPMM16A1823.", "It is on the module itself. Corsair: ver4.31. G.Skill: 04213X8810B. Kingston: DPMM16A1823."), |ui| {
                    let r = ui.add(egui::TextEdit::singleline(&mut self.label).desired_width(130.0).char_limit(20).hint_text("ver4.31").font(theme::mono(12.5)));
                    r.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, t.tx("Código da etiqueta", "Code on the label")));
                    if !self.label.trim().is_empty() && dies::of_label(&self.label).is_none() {
                        ui::badge(ui, t.tx("não reconhecido", "not recognised"), P.warn);
                    }
                });
            }
        });
        if vague {
            small(ui, t.tx("O mesmo modelo de memória pode vir com chips diferentes. Sem a revisão exata, o DarkHub usa os números mais cuidadosos.", "The same model of memory can come with different chips. Without the exact revision, DarkHub uses the most careful numbers."), P.muted);
        }
    }
    /// For who tunes by hand: each timing worked out for the speed, the kit and the chip.
    fn timings(&mut self, ui: &mut Ui, t: &I18n, s: &Scan, five: bool, own: &str) {
        let m: Vec<_> = s.modules().collect();
        let Some((now, sold)) = s.memory() else { return };
        let kit = m.iter().filter_map(|m| fps::kit(&m.part)).filter_map(|k| Some((k.0, k.1?))).max_by(|a, b| timings::ns(a.1, a.0).total_cmp(&timings::ns(b.1, b.0)));
        let speeds = timings::speeds(five);
        let near = |v: u32| speeds.iter().copied().min_by_key(|s| s.abs_diff(v)).unwrap_or(v);
        let mut speed = self.speed.unwrap_or(near(now.max(sold)));
        let chips = timings::chips(five);
        let found = self.found(s, five);
        let chosen = self.chip.unwrap_or(found).min(chips.len() - 1);
        let chip = chips[chosen];
        let am4 = s.facts.firmware.socket.contains("AM4") || (!five && s.cpu.contains("Ryzen"));
        let l = timings::rows(chip, speed, kit, am4);
        let mut cl = self.cl.or(l.iter().find(|r| r.name == "tCL (CL)").and_then(|r| r.start.parse().ok())).unwrap_or(16);
        ui::card(ui, |ui| {
            ui::setting(ui, "Gauge", t.tx("Velocidade", "Speed"), t.tx("A que você já deixou estável.", "The one you already made stable."), |ui| ui::combo("speed").selected_text(speed.to_string()).show_ui(ui, |ui| for v in speeds {
                if ui.selectable_value(&mut speed, *v, v.to_string()).changed() {
                    self.speed = Some(speed);
                    self.cl = None;
                }
            }));
            ui.separator();
            ui::setting(ui, "Chip", t.tx("Chip da memória", "Memory chip"), if found > 0 && chosen == found { t.tx("Identificado nos seus módulos.", "Identified on your modules.") } else { t.tx("Sem saber, os números ficam os mais cuidadosos.", "Without knowing it, the numbers stay the most careful.") }, |ui| ui::combo("chip").selected_text(tx(t, chip.name)).width(220.0).show_ui(ui, |ui| for (n, c) in chips.iter().enumerate() {
                if ui.selectable_label(n == chosen, tx(t, c.name)).clicked() {
                    self.chip = Some(n);
                    self.cl = None;
                }
            }));
            ui.separator();
            ui::setting(ui, "Timer", t.tx("Testar um CL", "Try a CL"), t.tx("O CL sozinho engana: o que conta é o tempo em nanossegundos na sua velocidade.", "CL alone is misleading: what counts is the time in nanoseconds at your speed."), |ui| if ui.add(egui::Slider::new(&mut cl, if five { 26..=66 } else { 12..=28 }).step_by(if five { 2.0 } else { 1.0 }).prefix("CL")).changed() {
                self.cl = Some(cl);
            });
        });
        let sec = |v: f32| format!("{} ns", t.num(f64::from(v), 1));
        let (word, tone) = [(t.tx("seguro", "safe"), P.ok), (t.tx("é a meta", "it is the goal"), P.warn), (t.tx("além da meta: só com chips escolhidos", "beyond the goal: only with picked chips"), P.bad)][timings::reach(chip, speed, kit, cl)];
        let tiles = [
            ("Tag", t.tx("Seu kit", "Your kit"), kit.map_or("--".into(), |k| sec(timings::ns(k.1, k.0))), kit.map_or(String::new(), |k| format!("{} CL{}", k.0, k.1)), part::ram()),
            ("Timer", t.tx("O que você escolheu", "What you picked"), sec(timings::ns(cl, speed)), format!("{speed} CL{cl}: {word}"), tone),
            ("Zap", t.tx("Tensão até", "Voltage up to"), format!("{} V", t.num(f64::from(chip.volts), 2)), t.tx("com vento na memória", "with air over the memory").into(), P.warn),
        ];
        ui::grid(ui, 230.0, tiles.len(), |ui, n| {
            let (icon, label, value, detail, tint) = &tiles[n];
            ui::metric(ui, Metric { icon, tint: *tint, label, value, detail, level: None, alarm: false, link: false });
        });
        rows(ui, ["Timing", t.tx("Comece com", "Start with"), t.tx("Meta", "Goal"), t.tx("O que faz", "What it does")], &l.iter().map(|r| [r.name, r.start.as_str(), r.goal.as_str(), tx(t, r.why)]).collect::<Vec<_>>());
        ui.horizontal(|ui| if ui::go(ui, "Check", t.tx("Conferir e fazer na BIOS", "Check and do it in the BIOS"), true).clicked() {
            let to = vec![(t.tx("Velocidade", "Speed").to_string(), speed.to_string()), ("CL".to_string(), cl.to_string())];
            self.agree = Some(for_bios(t, "xmp_expo", &to, own, true));
        });
        ui::notice(ui, P.warn, t.tx("Na BIOS, os timings ficam na mesma tela da velocidade, em DRAM Timing. Timing errado corrompe arquivos sem avisar: mude um por vez e teste.", "In the BIOS, the timings are on the same screen as the speed, under DRAM Timing. A wrong timing corrupts files with no warning: change one at a time and test."));
        ui::section(ui, t.tx("Como fazer", "How to do it"));
        steps(ui, t, timings::STEPS);
    }
    fn to_bios(&mut self, ui: &mut Ui, t: &I18n) {
        ui.add_space(4.0);
        if ui::more(ui, t.tx("Onde isto fica na sua BIOS", "Where this is in your BIOS")).clicked() {
            self.tab = Tab::Bios;
        }
    }

    // ------------------------------------------------------------ BIOS

    fn bios(&mut self, ui: &mut Ui, cx: &mut Cx, s: &Scan) {
        let t = cx.t;
        let f = &s.facts.firmware;
        let maker = bios::maker(f);
        ui::card(ui, |ui| ui.horizontal(|ui| {
            ui::glyph(ui, "Board", ui::here(ui.ctx()).tint, 46.0);
            ui.add_space(4.0);
            let wide = (ui.available_width() - 210.0).max(200.0);
            ui.allocate_ui(vec2(wide, 46.0), |ui| ui.vertical(|ui| {
                ui.set_width(wide);
                ui.spacing_mut().item_spacing.y = 2.0;
                let name = [f.board_maker.as_str(), f.board.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ");
                ui.label(RichText::new(if name.is_empty() { t.tx("Placa-mãe sem nome", "Motherboard without a name").into() } else { name }).font(theme::medium(15.0)).color(P.strong));
                let mut l = vec![format!("BIOS {} ({})", f.bios_version, crate::monitor::date(t, &f.bios_date))];
                l.push(format!("{} {}", t.tx("tecla ao ligar:", "key when it starts:"), maker.map_or(t.tx("Del ou F2", "Del or F2"), |m| m.key)));
                l.extend(s.secure_boot.map(|on| format!("Secure Boot {}", if on { t.tx("ligado", "on") } else { t.tx("desligado", "off") })));
                l.extend(s.tpm.map(|on| format!("TPM {}", if on { t.tx("ligado", "on") } else { t.tx("desligado", "off") })));
                small(ui, &l.join("  ·  "), P.soft);
            }));
            ui::at_right(ui, |ui| self.go_to_bios(ui, t, s, true));
        }).inner);
        if let Some(m) = maker {
            for x in m.notes {
                small(ui, tx(t, *x), P.muted);
            }
        }
        ui::section(ui, t.tx("O que mudar lá dentro", "What to change in there"));
        small(ui, t.tx("O que falta vem primeiro; o que já está certo, no fim. Mude uma coisa por vez, salve e teste antes da próxima.", "What is missing comes first; what is already right, last. Change one thing at a time, save and test before the next."), P.soft);
        let platform = bios::platform(f, &s.cpu);
        for (x, is) in bios::settings(platform, s) {
            self.setting(ui, t, x, is, maker, platform);
        }
        ui::section(ui, t.tx("Se o PC não ligar depois", "If the PC does not start after"));
        steps(ui, t, bios::RESCUE);
    }
    fn setting(&mut self, ui: &mut Ui, t: &I18n, x: &'static Setting, is: Is, maker: Option<&'static bios::Maker>, platform: bios::Platform) {
        let open = self.open == Some(x.id);
        let path = bios::path(maker, platform, x.id);
        ui::card(ui, |ui| {
            let r = ui::setting(ui, x.icon, tx(t, x.name), tx(t, x.what), |ui| {
                let r = ui::act(ui, if open { "ChevronUp" } else { "ChevronDown" }, if open { t.tx("Fechar", "Close") } else { t.tx("Como fazer", "How to") }, true);
                let (word, color) = match is {
                    Is::Good => (t.tx("já está certo", "already right"), P.ok),
                    Is::Could => (t.tx("ganhe aqui", "gain here"), P.warn),
                    _ => match x.risk { 0 => (t.tx("sem risco", "no risk"), P.soft), 1 => (t.tx("risco baixo", "low risk"), P.soft), 2 => (t.tx("risco médio", "medium risk"), P.warn), _ => (t.tx("risco alto", "high risk"), P.bad) },
                };
                ui::badge(ui, word, color);
                r
            });
            if r.clicked() {
                self.open = (!open).then_some(x.id);
            }
            if !open {
                return;
            }
            ui.separator();
            match &path {
                Some(p) => {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        for (n, step) in p.path.split(" > ").enumerate() {
                            if n > 0 {
                                ui::icon(ui, "ChevronRight", 12.0, P.muted);
                            }
                            ui.label(RichText::new(step).font(theme::mono(12.5)).color(P.text));
                        }
                    });
                    if !p.value.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(t.tx("Escolha:", "Choose:")).size(12.5).color(P.muted));
                            ui.label(RichText::new(p.value).font(theme::mono(12.5)).color(P.strong));
                        });
                    }
                    if !p.sure {
                        small(ui, t.tx("O caminho muda um pouco entre modelos e versões. Se não achar, use a busca da BIOS com o nome da opção.", "The path changes a little between models and versions. If you do not find it, search in the BIOS for the name of the option."), P.muted);
                    }
                }
                None => small(ui, &t.tx("O DarkHub não tem o caminho exato para esta placa. Procure por: {n}.", "DarkHub does not have the exact path for this board. Look for: {n}.").replace("{n}", x.names), P.soft),
            }
            for (k, v) in [(t.tx("Por que ajuda", "Why it helps"), x.why), (t.tx("Cuidado", "Mind"), x.mind), (t.tx("Para desfazer", "To undo"), x.undo)] {
                if !v[0].is_empty() {
                    ui.horizontal_top(|ui| {
                        ui.allocate_ui(vec2(96.0, 16.0), |ui| {
                            ui.set_min_width(96.0);
                            ui.label(RichText::new(k).size(12.0).color(P.muted));
                        });
                        small(ui, tx(t, v), P.soft);
                    });
                }
            }
        });
    }
    /// The button that restarts into the BIOS. On a PC that starts the old way, Windows has no way to ask for it.
    fn go_to_bios(&mut self, ui: &mut Ui, t: &I18n, s: &Scan, main: bool) {
        let text = t.tx("Reiniciar na BIOS", "Restart into the BIOS");
        let on = s.uefi && !self.restart.running();
        let r = if main { ui::go(ui, "Chip", text, on) } else { ui::act(ui, "Chip", text, on) };
        let r = if s.uefi { r } else { r.on_disabled_hover_text(t.tx("Este PC inicia no modo antigo (Legacy). Reinicie e aperte a tecla da BIOS assim que ele ligar.", "This PC starts in the old mode (Legacy). Restart and press the BIOS key as soon as it turns on.")) };
        if r.clicked() {
            (self.leaving, self.refused) = (true, None);
        }
    }
    fn leave(&mut self, ui: &Ui, t: &I18n, s: &Scan) {
        if let Some(e) = &self.refused {
            let text = format!("{}\n{e}", t.tx("O Windows não aceitou abrir a BIOS. Um programa aberto pode ter segurado o reinício, ou a placa-mãe não tem esse recurso: reinicie e aperte a tecla da BIOS ao ligar.", "Windows did not agree to open the BIOS. An open program may have held the restart, or the motherboard does not have this: restart and press the BIOS key when it turns on."));
            if ui::confirm(ui.ctx(), t, "bios-refused", t.tx("Não deu para abrir a BIOS", "The BIOS could not be opened"), text.trim(), t.tx("Tentar de novo", "Try again")).inspect(|again| {
                self.refused = None;
                self.leaving = *again;
            }).is_some() {
                return;
            }
        }
        if !self.leaving {
            return;
        }
        let mut text = t.tx("O PC reinicia agora e abre direto na BIOS. Salve o que estiver aberto: um programa com trabalho por salvar segura o reinício.\n\nPara sair de lá sem mudar nada, escolha Exit sem salvar (Discard).", "The PC restarts now and opens straight in the BIOS. Save what is open: a program with unsaved work holds the restart.\n\nTo leave it without changing anything, choose Exit without saving (Discard).").to_string();
        if s.bitlocker == Some(true) {
            text += t.tx("\n\nO disco do Windows está criptografado (BitLocker). Mudar Secure Boot, TPM ou atualizar a BIOS pode pedir a chave de recuperação: tenha-a em mãos antes, em account.microsoft.com/devices/recoverykey.", "\n\nThe Windows drive is encrypted (BitLocker). Changing Secure Boot or TPM, or updating the BIOS, may ask for the recovery key: have it at hand before, at account.microsoft.com/devices/recoverykey.");
        }
        if let Some(yes) = ui::confirm(ui.ctx(), t, "bios", t.tx("Reiniciar na BIOS agora?", "Restart into the BIOS now?"), &text, t.tx("Reiniciar agora", "Restart now")) {
            self.leaving = false;
            if yes {
                self.restart.start(ui.ctx(), fps::restart_to_firmware);
            }
        }
    }
}

impl dh_core::Page for Page {
    /// For the opening page of the section: what the checks found, in one card.
    fn widget(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        self.poll(ui.ctx());
        let known: Option<Vec<(Id, Is)>> = self.scan.as_ref().map(|s| fps::ALL.into_iter().map(|i| (i, s.is(i))).filter(|x| x.1 != Is::Absent).collect());
        let could: Vec<&str> = known.iter().flatten().filter(|x| x.1 == Is::Could).map(|x| tx(t, about(x.0).1)).collect();
        let title = t.tx("O que segura o seu FPS", "What holds your FPS back");
        let (line, tone) = match (&known, could.len()) {
            (None, _) => (t.tx("Olhando este PC...", "Looking at this PC...").to_string(), P.muted),
            (Some(l), _) if l.is_empty() => (t.tx("Não deu para ler este PC", "This PC could not be read").into(), P.muted),
            (_, 0) => (t.tx("Tudo certo neste PC", "All in order on this PC").into(), P.ok),
            (_, 1) => (t.tx("1 ponto a acertar", "1 thing to set right").into(), P.warn),
            (_, n) => (t.tx("{n} pontos a acertar", "{n} things to set right").replace("{n}", &n.to_string()), P.warn),
        };
        let names = could.iter().take(2).copied().collect::<Vec<_>>().join(", ");
        let resp = motion::staged(ui, |ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 118.0), Sense::click());
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{title}. {line}. {names}")));
            if !ui.is_rect_visible(r) {
                return resp;
            }
            let hot = ui::surface(ui, r, &resp, part::gpu(), false);
            let at = egui::Rect::from_center_size(egui::pos2(r.left() + 17.0 + 36.0, r.center().y), vec2(72.0, 72.0));
            let all = known.as_ref().map_or(0, Vec::len);
            let good = known.iter().flatten().filter(|x| x.1 == Is::Good).count();
            let (share, text) = if all > 0 { (Some(good as f32 / all as f32), format!("{good}/{all}")) } else { (None, String::new()) };
            ui::ring(&mut ui.new_child(egui::UiBuilder::new().max_rect(at)), 72.0, share, tone, t.tx("Pontos certos", "Points in order"), &text);
            let left = at.right() + 16.0;
            let wide = r.right() - 14.0 - left;
            let l = [
                (ui::text_in(ui, title, egui::FontId::proportional(12.0), ui::quiet(hot), wide, 1), 0.0),
                (ui::text_in(ui, &line, theme::display(17.0), P.strong, wide, 1), 2.0),
                (ui::text_in(ui, &names, egui::FontId::proportional(12.5), P.soft, wide, 2), 4.0),
            ];
            let l = &l[..if names.is_empty() { 2 } else { 3 }];
            let mut y = r.center().y - l.iter().map(|x| x.0.size().y + x.1).sum::<f32>() / 2.0;
            for (g, gap) in l {
                y += gap;
                ui.painter().galley(egui::pos2(left, y), g.clone(), P.text);
                y += g.size().y;
            }
            resp
        });
        if resp.clicked() {
            nav::go_to(cx, "maxfps", "");
        }
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        self.poll(ui.ctx());
        let scan = self.scan.clone();
        let mut again = false;
        ui::head(ui, t, |ui| {
            again = ui::again(ui, t, self.look.running());
            if self.tab != Tab::Bios && let Some(s) = &scan {
                self.go_to_bios(ui, t, s, false);
            }
        });
        if again {
            self.read(ui.ctx());
        }
        let was = self.tab;
        let mut tab = self.tab;
        ui::tabs_with(ui, &mut tab, &[(Tab::Overview, "Gauge", t.tx("Este PC", "This PC")), (Tab::Card, "Gpu", t.tx("Placa de vídeo", "Graphics card")), (Tab::Processor, "Cpu", t.tx("Processador", "Processor")), (Tab::Memory, "MemoryStick", t.tx("Memória", "Memory")), (Tab::Bios, "Chip", "BIOS")]);
        self.tab = tab;
        let Some(s) = scan else {
            ui::waiting(ui, t, None, 5, 64.0);
            return;
        };
        ui.scope(|ui| {
            ui.multiply_opacity(motion::changed(ui.ctx(), egui::Id::unique("fps-tab"), was as usize));
            match was {
                Tab::Overview => self.overview(ui, cx, &s),
                Tab::Card => self.card(ui, cx, &s),
                Tab::Processor => self.processor(ui, cx, &s),
                Tab::Memory => self.memory(ui, cx, &s),
                Tab::Bios => self.bios(ui, cx, &s),
            }
        });
        self.leave(ui, t, &s);
        self.confirm(ui, t);
    }
    fn start(&mut self, _: &egui::Context) {
        fps::watch();
        std::thread::spawn(|| TUNER.start());
    }
    fn open_tab(&mut self, tab: &str) {
        // "bios:xmp_expo" opens the steps of one setting
        let (tab, more) = tab.split_once(':').unwrap_or((tab, ""));
        self.tab = match tab {
            "gpu" | "card" => Tab::Card,
            "cpu" => Tab::Processor,
            "ram" | "memory" => Tab::Memory,
            "bios" => Tab::Bios,
            _ => Tab::Overview,
        };
        self.open = bios::SETTINGS.iter().map(|s| s.id).find(|id| *id == more);
        self.leaving = more == "ask";
        self.setup = match more { "light" => Setup::Light, "more" => Setup::More, "most" => Setup::Most, "less" => Setup::Less, _ => Setup::Ideal };
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        let v = TUNER.view();
        match (v.state, v.card) {
            (State::Asking(..), _) => Some((t.tx("Confirme o ajuste", "Confirm the tune").into(), P.warn)),
            (_, Some(Ok(c))) if is_overclock(&c.now, &c) => Some((t.tx("Overclock ligado", "Overclock on").into(), P.warn)),
            (_, Some(Ok(c))) if !c.now.is_normal() => Some((t.tx("Placa ajustada", "Card tuned").into(), P.ok)),
            _ => None,
        }
    }
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        Some(Box::new(|| TUNER.close()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::{Facts, Firmware, Module};
    use crate::fps::Video;
    use crate::testkit;
    use dh_core::i18n::Lang;
    use egui_kittest::kittest::Queryable;

    fn page(tab: Tab, locked: bool) -> Page {
        let module = Module { kind: "DDR5".into(), form: "DIMM".into(), size: 16 << 30, rated: Some(4800), running: Some(4800), part: "F5-6000J3038F16G".into(), ..Default::default() };
        let firmware = Firmware { board_maker: "ASUSTeK COMPUTER INC.".into(), board: "TUF GAMING B650-PLUS".into(), bios_version: "1234".into(), bios_date: "01/01/2023".into(), socket: "AM5".into(), modules: vec![module.clone(), module], ..Default::default() };
        let video = Video { name: "AMD Radeon RX 7800 XT".into(), maker: Maker::Amd, vram: 16 << 30, window: Some(1 << 28), main: true };
        let scan = Scan { facts: Facts { firmware, ..Default::default() }, cpu: "AMD Ryzen 7 7800X3D 8-Core Processor".into(), video: vec![video], uefi: true, secure_boot: Some(false), tpm: Some(true), bitlocker: Some(locked), build: 26100, plan: Some(2), hags: Some(true), ..Default::default() };
        Page { tab, scan: Some(scan), ..Default::default() }
    }
    #[test]
    fn every_tab_says_what_is_of_this_pc() {
        for (tab, pt, en) in [
            (Tab::Overview, "vendida para 6000", "sold for 6000"),
            (Tab::Card, "Números da Radeon RX 7000", "Numbers of the Radeon RX 7000"),
            (Tab::Processor, "Ryzen 7000X3D", "Ryzen 7000X3D"),
            (Tab::Memory, "Números de DDR5 / Ryzen", "Numbers of DDR5 / Ryzen"),
            (Tab::Bios, "O que mudar lá dentro", "What to change in there"),
        ] {
            testkit::wait(&mut testkit::screen(page(tab, false), Lang::Pt), pt);
            testkit::wait(&mut testkit::screen(page(tab, false), Lang::En), en);
        }
    }
    fn card() -> Card {
        Card { uuid: "a".into(), name: "NVIDIA GeForce RTX 5060".into(), core: Some((-1000, 1000)), memory: Some((-1000, 3000)), power: Some(gpu_oc::Power { min: 123, normal: 145, max: 145 }), top: 3090, now: Tune::default() }
    }
    #[test]
    fn the_choices_of_a_card_stay_inside_its_limits() {
        let l = know::card("NVIDIA GeForce RTX 5060", false).unwrap().tune.unwrap();
        let of = |s| offer(&l, &card(), s);
        assert_eq!(of(Setup::Ideal), Tune { core: 100, memory: 500, power: None, cap: None });
        assert_eq!(of(Setup::Light), Tune { core: 50, memory: 250, power: None, cap: None });
        assert_eq!(of(Setup::More), Tune { core: 175, memory: 1250, power: None, cap: None });
        assert_eq!(of(Setup::Most), Tune { core: 250, memory: 2000, power: None, cap: None });
        assert_eq!(of(Setup::Less), Tune { core: 100, memory: 0, power: None, cap: Some(2626) });
        let more = Card { power: Some(gpu_oc::Power { min: 123, normal: 145, max: 160 }), ..card() };
        assert_eq!([Setup::Ideal, Setup::More].map(|s| offer(&l, &more, s).power), [None, Some(160)]);
        assert!([Setup::Light, Setup::Ideal, Setup::More, Setup::Most, Setup::Less].iter().all(|x| is_overclock(&of(*x), &card())));
        assert!(!is_overclock(&Tune { core: -50, power: Some(130), cap: Some(2000), memory: 0 }, &card()) && is_overclock(&Tune { power: Some(150), ..Default::default() }, &more));
    }
    #[test]
    fn the_button_opens_a_setting_that_this_pc_has() {
        let of = |cpu: &str, socket: &str, x, memory| {
            let mut s = page(Tab::Processor, false).scan.unwrap();
            (s.cpu, s.facts.firmware.socket) = (cpu.into(), socket.into());
            setting_of(&s, &know::setup(know::processor(cpu).unwrap(), x), memory)
        };
        assert_eq!(of("AMD Ryzen 7 5700X 8-Core Processor", "AM4", Setup::Ideal, true), Some("curve_optimizer"));
        assert_eq!(of("AMD Ryzen 5 3600 6-Core Processor", "AM4", Setup::Most, false), Some("pbo"));
        assert_eq!(of("13th Gen Intel(R) Core(TM) i7-13700K", "LGA1700", Setup::Less, false), Some("intel_undervolt"));
        assert_eq!(of("Intel(R) Core(TM) i7-9700K CPU @ 3.60GHz", "LGA1151", Setup::Ideal, true), Some("xmp_expo"));
        assert_eq!(of("AMD Ryzen 7 7745HX with Radeon Graphics", "FL1", Setup::Ideal, false), None);
    }
    #[test]
    fn the_opening_page_says_what_holds_the_fps_back() {
        struct Opening(Page);
        impl dh_core::Page for Opening {
            fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
                for wide in [480.0, 300.0] {
                    let r = ui.allocate_ui(vec2(wide, 118.0), |ui| {
                        ui.set_width(wide);
                        self.0.widget(ui, cx);
                    }).response.rect;
                    assert_eq!(r.size(), vec2(wide, 118.0));
                }
            }
        }
        let p = page(Tab::Overview, false);
        let could = fps::ALL.into_iter().filter(|i| p.scan.as_ref().unwrap().is(*i) == Is::Could).count();
        assert!(could > 1);
        testkit::wait(&mut testkit::screen(Opening(p), Lang::Pt), &format!("O que segura o seu FPS. {could} pontos a acertar. Velocidade da memória, "));
        let none = Page { scan: Some(Scan::default()), ..Default::default() };
        testkit::wait(&mut testkit::screen(Opening(none), Lang::En), "What holds your FPS back. ");
    }
    #[test]
    fn what_to_mind_of_a_card_is_shown() {
        let mut p = page(Tab::Card, false);
        p.scan.as_mut().unwrap().video[0].name = "Intel(R) Arc(TM) B580 Graphics".into();
        testkit::wait(&mut testkit::screen(p, Lang::En), "Resizable BAR");
    }
    #[test]
    fn every_part_has_its_suggestions() {
        for (tab, setup, says) in [
            (Tab::Card, Setup::Ideal, "OVERCLOCK"), (Tab::Card, Setup::Less, "UNDERVOLT"),
            (Tab::Card, Setup::Light, "OVERCLOCK LEVE"), (Tab::Card, Setup::Most, "ENTUSIASTA"), (Tab::Processor, Setup::Ideal, "Curve Optimizer"), (Tab::Processor, Setup::Light, "OVERCLOCK LEVE"), (Tab::Processor, Setup::Less, "UNDERVOLT"),
            (Tab::Memory, Setup::Ideal, "O perfil do seu kit"), (Tab::Memory, Setup::Most, "tRFC"), (Tab::Memory, Setup::Most, "Identificado nos seus módulos"), (Tab::Memory, Setup::Ideal, "SK Hynix, 16 Gb"),
        ] {
            testkit::wait(&mut testkit::screen(Page { setup, ..page(tab, false) }, Lang::Pt), says);
        }
    }
    #[test]
    fn the_chip_of_the_memory_is_named_or_asked_for() {
        let mut p = page(Tab::Memory, false);
        for m in &mut p.scan.as_mut().unwrap().facts.firmware.modules {
            (m.kind, m.part, m.rated, m.running) = ("DDR4".into(), "CMK16GX4M2A2400C16".into(), Some(2400), Some(2400));
        }
        p.scan.as_mut().unwrap().cpu = "AMD Ryzen 7 5700".into();
        let mut h = testkit::screen(p, Lang::Pt);
        testkit::wait(&mut h, "Chip não identificado");
        h.state_mut().label = "ver9".into();
        testkit::wait(&mut h, "não reconhecido");
        h.state_mut().label = "ver4.31".into();
        testkit::wait(&mut h, "Samsung B-die, 8 Gb");
        let s = h.state().scan.clone().unwrap();
        assert_eq!(h.state().found(&s, false), 1);
        // two kinds of chips: the careful numbers
        h.state_mut().scan.as_mut().unwrap().facts.firmware.modules[0].part = "HMA81GU6DJR8N-XN".into();
        let s = h.state().scan.clone().unwrap();
        assert_eq!(h.state().found(&s, false), 0);
    }
    /// Nothing goes on before each point is checked. Never says yes to a card: the one of this PC is real.
    #[test]
    fn a_suggestion_is_checked_by_the_person_first() {
        let t = I18n::new(Lang::Pt);
        let mut h = testkit::screen(Page { agree: Some(for_card(&t, &card(), Tune { core: 100, ..Default::default() }, Some(48.0))), ..page(Tab::Card, false) }, Lang::Pt);
        testkit::wait(&mut h, "isto é um overclock");
        h.get_by_label("Fazer overclock").click();
        (0..10).for_each(|_| h.step());
        assert!(h.state().agree.is_some() && TUNER.view().state == State::Rest, "not without the checks");
        h.get_by_label("Cancelar").click();
        (0..30).for_each(|_| h.step());
        assert!(h.state().agree.is_none() && TUNER.view().state == State::Rest);

        let mut h = testkit::screen(page(Tab::Processor, false), Lang::Pt);
        testkit::wait(&mut h, "Conferir e fazer na BIOS");
        h.get_by_label("Conferir e fazer na BIOS").click();
        testkit::wait(&mut h, "Isto serve para o seu PC?");
        for text in ["Minhas peças são estas", "No teste do processador", "Anotei os valores", "Entendo que isto"] {
            h.get_by_label_contains(text).click();
            (0..3).for_each(|_| h.step());
        }
        h.get_by_label("Ver o caminho na BIOS").click();
        (0..30).for_each(|_| h.step());
        assert!(h.state().tab == Tab::Bios && h.state().open == Some("curve_optimizer") && h.state().agree.is_none());
    }
    #[test]
    fn the_restart_asks_first_and_warns_of_the_encrypted_drive() {
        for locked in [false, true] {
            let mut h = testkit::screen(page(Tab::Bios, locked), Lang::Pt);
            testkit::wait(&mut h, "Reiniciar na BIOS");
            h.get_by_label("Reiniciar na BIOS").click();
            testkit::wait(&mut h, "Reiniciar na BIOS agora?");
            assert_eq!(h.query_all_by_label_contains("BitLocker").any(|n| format!("{n:?}").contains("chave de recuperação")), locked);
            h.get_by_label("Cancelar").click();
            (0..30).for_each(|_| h.step());
            assert!(!h.state().leaving && !h.state().restart.running());
        }
    }
    #[test]
    fn the_steps_of_a_setting_open_from_the_overview() {
        let mut h = testkit::screen(page(Tab::Overview, false), Lang::En);
        testkit::wait(&mut h, "sold for 6000");
        h.get_all_by_label("See in the BIOS").next().unwrap().click();
        testkit::wait(&mut h, "Ai Overclock Tuner");
        testkit::wait(&mut h, "EXPO I / DOCP I");
    }
}
