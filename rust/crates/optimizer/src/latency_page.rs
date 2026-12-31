//! Ultra Low Latency: one switch and how each part of it is, live numbers, the game, and what stays beside it while playing.
//! The tweaks one by one are a view of their own.
use crate::about::tx;
use crate::latency::{Config, Order, State, Step, TWEAKS, guard, lock, parse_hotkey, preset, valid_host};
use crate::optimizer_page::{Card, card, goes_back, group, group_head, inner, small, to_top};
use crate::widget;
use crate::work::{reason, why};
use dh_core::i18n::I18n;
use dh_core::sensors::Snapshot;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job, Metric};
use dh_core::{Background, Cx, Page, motion, sys};
use eframe::egui::{self, Align, Color32, Id, Key, Layout, Margin, Pos2, Rect, RichText, Role, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};
use std::path::{Path, PathBuf};
use std::sync::{atomic::Ordering::Relaxed, mpsc};
use std::time::Duration;

const NAME: &str = "Ultra Low Latency";

#[derive(Default)]
pub struct LatencyPage {
    /// What the person is editing; it follows the stored settings.
    c: Option<Config>,
    save: Job<Result<(), String>>,
    pick: ui::Ask<PathBuf>,
    error: String,
    /// What the big switch was moved to, until Windows has answered.
    asked: Option<bool>,
    /// The tweaks one by one are open, and were in the last frame.
    inside: bool,
    drawn: bool,
    /// The next keys are the new shortcut.
    catching: bool,
    /// Does DarkHub open with Windows? Asked each time the page opens.
    boot: Option<bool>,
    asking_boot: Job<Option<bool>>,
    setting_boot: Job<Result<(), String>>,
    looked: bool,
    /// Only the real app gives things back at the end; pictures and tests never started anything.
    started: bool,
}

/// Icon, name, what it gives, and what is good to know before choosing it.
fn part(id: &str) -> (&'static str, [[&'static str; 2]; 3]) {
    match id {
        "powerPlanHigh" => ("Zap", [tx("Energia no máximo", "Full power"), tx("O processador não desacelera", "The processor does not slow down"), tx("Se o seu plano de energia já for de alto desempenho, ele fica como está.", "If your power plan is already a high performance one, it stays as it is.")]),
        "processPriorityHigh" => ("Rocket", [tx("Jogo na frente", "Game first"), tx("Primeiro na fila do processador", "First in line for the processor"), tx("Prioridade alta quando o jogo abre, menos nos que têm anti-cheat. Ao desligar, volta à de antes.", "High priority when the game opens, except in those with an anti-cheat. It goes back to the old one when turned off.")]),
        "disableMouseAcceleration" => ("Mouse", [tx("Mouse direto", "Direct mouse"), tx("O ponteiro segue a sua mão", "The pointer follows your hand"), tx("Sem a aceleração do Windows, a mesma distância na mesa dá sempre a mesma na tela.", "Without the acceleration of Windows, the same distance on the desk is always the same on the screen.")]),
        "timerResolution05" => ("Timer", [tx("Timer em 0,5 ms", "0.5 ms timer"), tx("Esperas mais curtas", "Shorter waits"), tx("O Windows 11 dá este timer só a quem pede. Para valer no jogo, ligue Timer global no Otimizador, em Jogos.", "Windows 11 gives this timer only to who asks. For the game to get it, turn on Global timer in the Optimizer, under Games.")]),
        "disableFullscreenOptimizations" => ("Expand", [tx("Tela cheia exclusiva", "Exclusive fullscreen"), tx("Em jogos que ainda têm esse modo", "In games that still have that mode"), tx("Tira as otimizações de tela cheia do Windows, só no jogo escolhido. O overlay pode não aparecer nele, e o clipe pode travar.", "Takes away the fullscreen optimizations of Windows, only in the chosen game. The overlay may not show in it, and the clip may freeze.")]),
        "gpuHighPerformance" => ("Gpu", [tx("Placa de vídeo mais forte", "Strongest graphics card"), tx("Só muda em PC com duas placas", "Only matters with two cards"), tx("O jogo usa a placa mais forte. Se ele já estiver aberto, vale na próxima vez.", "The game uses the strongest card. If it is already open, it counts the next time.")]),
        "qosForExe" => ("Send", [tx("Pacotes do jogo primeiro", "Game packets first"), tx("Se o seu roteador respeitar a marca (QoS)", "If your router honours the mark (QoS)"), tx("O Windows marca os pacotes do jogo como urgentes. Muitos roteadores ignoram a marca.", "Windows marks the packets of the game as urgent. Many routers ignore the mark.")]),
        "tcpStack" => ("Network", [tx("Rede sem agrupar", "Network without grouping"), tx("Cada pacote é entregue na hora", "Each packet is delivered at once"), tx("Desliga recursos que juntam e marcam pacotes TCP. Pode baixar a velocidade máxima de download.", "Turns off features that join and mark TCP packets. May lower the top download speed.")]),
        "dnsCloudflare" => ("Globe", [tx("DNS da Cloudflare", "Cloudflare DNS"), tx("Só enquanto estiver ligado", "Only while it is on"), tx("Troca quem acha o endereço dos servidores. Não muda o ping de quem já está conectado.", "Changes who finds the address of the servers. It does not change the ping of who is already connected.")]),
        _ => ("XSquare", [tx("Fechar o que fica de fundo", "Close what runs behind"), tx("OneDrive, Game Bar e Pesquisa", "OneDrive, Game Bar and Search"), tx("A Pesquisa e a Game Bar voltam quando você usar. O OneDrive para de sincronizar até você abrir de novo ou entrar no Windows outra vez.", "Search and Game Bar return when you use them. OneDrive stops syncing until you open it again or sign in to Windows again.")]),
    }
}
fn name(id: &str, t: &I18n) -> &'static str {
    let [name, ..] = part(id).1;
    t.tx(name[0], name[1])
}

/// How a part that was turned on went, in few words, and the rest for who points at it.
fn step(t: &I18n, s: &Step) -> (Color32, &'static str, String) {
    match s {
        Step::Ok => (P.ok, t.tx("Ligado", "On"), String::new()),
        Step::Limited("anticheat") => (P.soft, t.tx("Este jogo tem anti-cheat", "This game has an anti-cheat"), t.tx("Mudar a prioridade dele por fora pode parecer trapaça. O DarkHub não mexe nela; o resto vale.", "Changing its priority from outside may look like cheating. DarkHub leaves it alone; the rest applies.").into()),
        Step::Limited("two-dies") => (P.soft, t.tx("Neste processador, melhor não", "Better not on this processor"), t.tx("Este Ryzen descansa metade dos núcleos durante o jogo, e o plano de alto desempenho acordaria todos. A AMD indica o Equilibrado, então o plano ficou como está.", "This Ryzen rests half of its cores during a game, and the high performance plan would wake them all. AMD recommends Balanced, so the plan stayed as it is.").into()),
        Step::Limited(_) => (P.warn, t.tx("Só para o DarkHub", "Only for DarkHub"), { let [.., more] = part("timerResolution05").1; t.tx(more[0], more[1]).into() }),
        Step::Waiting => (P.soft, t.tx("Espera o jogo abrir", "Waits for the game to open"), String::new()),
        Step::NeedsGame => (P.warn, t.tx("Escolha o jogo aqui embaixo", "Choose the game below"), String::new()),
        Step::Failed(e) => (P.bad, t.tx("Não deu certo", "Did not work"), if e == "previous-restore-pending" { t.t("ull.page.reason.previous-restore-pending").into() } else { reason(t, e) }),
    }
}

/// "cs2" from the path of the game.
fn game(exe: &str) -> String {
    Path::new(exe).file_stem().map_or(String::new(), |n| n.to_string_lossy().into_owned())
}

/// "Ctrl+Shift+F9" from the keys of this frame; nothing while only Ctrl, Alt or Shift are down.
fn pressed(i: &egui::InputState) -> Option<String> {
    i.events.iter().find_map(|e| match e {
        egui::Event::Key { key, pressed: true, modifiers: m, .. } => {
            let mut keys: Vec<&str> = [(m.ctrl, "Ctrl"), (m.alt, "Alt"), (m.shift, "Shift")].iter().filter(|x| x.0).map(|x| x.1).collect();
            keys.push(key.name());
            let s = keys.join("+");
            parse_hotkey(&s).map(|_| s)
        }
        _ => None,
    })
}

/// The switch among the things that work in the background: with a game it waits for it, without one it turns on now.
fn switched(c: &mut Config, on: bool) -> Option<Order> {
    c.auto = on && !c.game.is_empty();
    if !on { Some(Order::Off(true)) } else { (!c.auto).then_some(Order::On) }
}

/// The switch of the whole page. It is never locked: a new order waits for the one being done.
fn lever(ui: &mut Ui, r: Rect, on: bool, busy: bool) -> bool {
    let resp = ui.interact(r, ui.scope_id().with("lever"), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Switch, true, on, NAME));
    let v = motion::to(ui.ctx(), resp.id.with("on"), f32::from(u8::from(on)), motion::BASE);
    let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered(), motion::FAST);
    let (p, round) = (ui.painter(), r.height() / 2.0);
    p.rect_filled(r.expand(7.0), round + 7.0, P.corona.gamma_multiply(0.07 * v + 0.03 * hot));
    p.rect(r, round, P.bg.lerp_to_gamma(P.corona, v), Stroke::new(1.5, P.line_strong.lerp_to_gamma(P.soft, hot).lerp_to_gamma(P.corona, v)), StrokeKind::Inside);
    let c = pos2(egui::lerp(r.left() + round..=r.right() - round, v), r.center().y);
    p.circle_filled(c, round - 7.0 + hot, P.raised.lerp_to_gamma(P.line_strong, hot).lerp_to_gamma(P.ink, v));
    if resp.has_focus() {
        p.rect_stroke(r.expand(3.0), round + 3.0, Stroke::new(1.5, P.corona), StrokeKind::Outside);
    }
    if busy {
        ui::spinner(&mut ui.new_child(UiBuilder::new().id_salt("busy").max_rect(Rect::from_center_size(c, Vec2::splat(18.0)))));
    } else {
        ui::icon_at(ui, "Power", c, 18.0, P.corona);
    }
    resp.clicked()
}

/// A line of settings of a `group`.
fn setting<R>(ui: &mut Ui, icon: &'static str, title: &str, help: &str, control: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new().inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| ui::setting(ui, icon, title, help, control)).inner
}

/// The live numbers.
fn numbers(ui: &mut Ui, t: &I18n, c: &Config, s: &State, m: &Snapshot) {
    let pct = |v: Option<f32>| v.map_or("--".to_string(), |v| format!("{v:.0}%"));
    let risen = s.alert.is_some_and(|a| a.elapsed().as_secs() < 8);
    let gpu = m.main_gpu();
    let load = gpu.and_then(|g| g.load);
    let timer = s.timer.map_or("--".into(), |v| format!("{} ms", t.num(v, 2)));
    let waits = match s.timer {
        Some(v) if v <= 0.6 => t.tx("O mais rápido", "The fastest"),
        Some(v) if v <= 2.5 => t.tx("Um programa pediu", "A program asked"),
        Some(_) => t.tx("O padrão do Windows", "The Windows default"),
        None => "",
    };
    let drivers = m.kernel().map_or("--".into(), |v| format!("{}%", t.num(v.into(), 1)));
    let core = m.kernel_peak.as_ref().map_or(String::new(), |(n, v)| format!("{} {}: {}%", t.tx("Núcleo", "Core"), n.rsplit(',').next().unwrap_or(n), t.num((*v).into(), 1)));
    let ping = s.ping.map_or("--".into(), |p| format!("{p} ms"));
    let (cpu, card, ram) = (pct(m.cpu_load), pct(load), pct(m.ram_pct()));
    let clock = m.cpu_clock.map_or(String::new(), |v| format!("{} GHz", t.num(f64::from(v) / 1000.0, 1)));
    let used = format!("{} {} {}", t.bytes(m.ram_used as f64), t.tx("de", "of"), t.bytes(m.ram_total as f64));
    let share = |v: Option<f32>| v.map(|v| v / 100.0);
    // the family is known to who bought it; the number is what fits
    let model = gpu.map_or("", |g| ["NVIDIA GeForce ", "NVIDIA ", "AMD Radeon ", "Intel(R) "].iter().find_map(|p| g.name.strip_prefix(p)).unwrap_or(&g.name));
    let cells = [
        Metric { icon: "Timer", tint: P.violet, label: t.tx("Timer do Windows", "Windows timer"), value: &timer, detail: waits, level: None, alarm: false, link: false },
        Metric { icon: "Activity", tint: P.rose, label: t.tx("Drivers (DPC)", "Drivers (DPC)"), value: &drivers, detail: &core, level: None, alarm: false, link: false },
        Metric { icon: "Wifi", tint: P.lime, label: "Ping", value: &ping, detail: if risen { t.tx("Subiu agora", "It just rose") } else { &c.ping_host }, level: None, alarm: false, link: false },
        Metric { icon: "Cpu", tint: P.sky, label: t.tx("Processador", "Processor"), value: &cpu, detail: &clock, level: share(m.cpu_load), alarm: false, link: false },
        Metric { icon: "Gpu", tint: theme::part::gpu(), label: t.tx("Placa de vídeo", "Graphics card"), value: &card, detail: model, level: share(load), alarm: false, link: false },
        Metric { icon: "MemoryStick", tint: theme::part::ram(), label: t.tx("Memória", "Memory"), value: &ram, detail: &used, level: share(m.ram_pct()), alarm: true, link: false },
    ];
    // six in a line, or two lines of three: never one alone at the end
    ui::grid(ui, if ui.available_width() < 950.0 { 200.0 } else { 150.0 }, cells.len(), |ui, n| {
        let r = ui::metric(ui, cells[n]);
        // the two that nobody knows by name
        match n {
            0 => _ = r.on_hover_text(t.tx("De quanto em quanto tempo o Windows acorda quem está esperando. Quanto menor, mais regular o jogo.", "How often Windows wakes up who is waiting. The smaller, the steadier the game.")),
            1 => _ = r.on_hover_text(t.tx("Quanto do processador os drivers estão usando agora. Picos altos aqui viram engasgos no jogo e no som.", "How much of the processor the drivers are using now. High peaks here become stutters in the game and the sound.")),
            _ => {}
        }
    });
}

impl LatencyPage {
    /// The page from what is known. What it asks for goes back as an order; false: a text is still being typed.
    fn draw(&mut self, ui: &mut Ui, t: &I18n, m: &Snapshot, c: &mut Config, s: &State) -> (Option<Order>, bool) {
        if std::mem::replace(&mut self.drawn, self.inside) != self.inside {
            to_top(ui);
        }
        ui.multiply_opacity(motion::changed(ui.ctx(), Id::unique("latency-view"), usize::from(self.inside)));
        // on with another choice than the one on the screen
        let other = s.on && self.asked.is_none() && (s.applied != c.chosen() || s.applied_game != c.game);
        if self.inside { self.one_by_one(ui, t, c, s, other) } else { (self.main(ui, t, m, c, s, other), true) }
    }

    fn main(&mut self, ui: &mut Ui, t: &I18n, m: &Snapshot, c: &mut Config, s: &State, other: bool) -> Option<Order> {
        ui::head(ui, t, |ui| self.inside = ui::act(ui, "Sliders", t.tx("Avançado", "Advanced"), true).clicked());
        if !self.error.is_empty() {
            ui::notice(ui, P.bad, &self.error);
        }
        let mut order = None;
        if !s.pending.is_empty() {
            ui::notice(ui, P.warn, &format!("{}. {}{}", t.t("ull.page.restore.title"), t.t("ull.page.restore.body"), s.pending.iter().map(|(id, e)| format!("\n·  {}: {}", name(id, t), why(t, e))).collect::<String>()));
            // on, it is tried again when it is turned off
            if !s.on && ui::act(ui, "RotateCcw", t.t("ull.page.restore.retry"), !s.busy).clicked() {
                order = Some(Order::Restore);
            }
        }
        order = self.hero(ui, t, c, s, other).or(order);
        self.parts(ui, t, c, s);
        numbers(ui, t, c, s, m);
        ui::grid(ui, 420.0, 2, |ui, n| if n == 0 { self.game(ui, t, c) } else { self.beside(ui, t, c, s) });
        order
    }

    /// The eclipse of the page, lit while it is on, what is happening, and the switch.
    fn hero(&mut self, ui: &mut Ui, t: &I18n, c: &Config, s: &State, other: bool) -> Option<Order> {
        const TALL: f32 = 164.0;
        let on = self.asked.unwrap_or(s.on);
        let mut order = None;
        motion::staged(ui, |ui| {
            let tint = ui::here(ui.ctx()).tint;
            let lit = motion::to(ui.ctx(), ui.scope_id().with("lit"), f32::from(u8::from(on)), motion::SLOW);
            let (_, r) = ui.allocate_space(vec2(ui.available_width(), TALL));
            ui.painter().add(ui::plate(r, P.card, P.line.lerp_to_gamma(tint, 0.45 * lit)));
            let eye = pos2(r.left() + 96.0, r.center().y);
            ui::glow(ui, r.shrink(1.0), eye, 480.0, tint, 0.04 + 0.15 * lit);
            let edge = |v: f32| (v / 26.0).clamp(0.0, 1.0);
            let light = |q: Pos2| (0.3 + 0.7 * lit) * edge(q.x - r.left()) * edge(q.y - r.top()) * edge(r.bottom() - q.y) * (1.0 - (q.x - eye.x) / 230.0).clamp(0.0, 1.0);
            ui::engraving(&ui.painter().with_clip_rect(ui.clip_rect().intersect(r)), eye, 55.0, 98.0 + 130.0 * lit, 180, tint.gamma_multiply(0.5), light);
            ui::glyph_at(ui, "Flame", P.muted.lerp_to_gamma(tint, lit), Rect::from_center_size(eye, Vec2::splat(100.0)), lit);
            let switch = Rect::from_center_size(pos2(r.right() - 78.0, r.center().y), vec2(96.0, 50.0));
            if lever(ui, switch, on, self.asked.is_some()) {
                order = Some(if on { Order::Off(true) } else { Order::On });
            }
            let there = s.game.is_some();
            let (title, line) = match self.asked {
                Some(true) => (t.tx("Ligando", "Turning on"), t.tx("O Windows pode levar até um minuto.", "Windows can take up to a minute.").to_string()),
                Some(false) => (t.tx("Desligando", "Turning off"), t.tx("Devolvendo tudo como estava.", "Giving everything back as it was.").into()),
                None if s.on && there => (t.tx("Ligado", "On"), format!("{} {}", game(&c.game), t.tx("está aberto. Tudo volta ao desligar.", "is open. Everything goes back when turned off."))),
                None if s.on && !c.game.is_empty() => (t.tx("Ligado", "On"), format!("{} {}.", t.tx("Esperando abrir:", "Waiting for:"), game(&c.game))),
                None if s.on => (t.tx("Ligado", "On"), t.tx("Tudo volta ao desligar ou ao fechar o DarkHub.", "Everything goes back when turned off or when DarkHub closes.").into()),
                None if c.auto && !c.game.is_empty() => (t.tx("Esperando o jogo", "Waiting for the game"), format!("{} {}.", t.tx("Liga sozinho quando abrir", "Turns on by itself when this opens:"), game(&c.game))),
                None => (t.tx("Desligado", "Off"), t.tx("Ligue antes de jogar. Depois tudo volta ao que era.", "Turn it on before playing. Then everything goes back.").into()),
            };
            let tall = if other { 94.0 } else { 52.0 };
            let words = Rect::from_min_max(pos2(eye.x + 92.0, r.center().y - tall / 2.0), pos2(switch.left() - 24.0, r.bottom()));
            let mut ui = ui.new_child(UiBuilder::new().id_salt("words").max_rect(words).layout(Layout::top_down(Align::Min)));
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(RichText::new(title).font(theme::display(23.0)).color(P.strong));
            ui.add(egui::Label::new(RichText::new(line).size(13.0).color(P.soft)).truncate());
            if other {
                ui.add_space(7.0);
                if ui::go(&mut ui, "Check", t.tx("Aplicar a nova escolha", "Apply the new choice"), true).clicked() {
                    order = Some(Order::On);
                }
            }
        });
        order
    }

    /// What it does: one card for each part, that says how it is while it is on.
    fn parts(&mut self, ui: &mut Ui, t: &I18n, c: &Config, s: &State) {
        let chosen = if s.on { s.applied.clone() } else { c.chosen() };
        if chosen.is_empty() && card(ui, &Card { icon: "Sliders", tint: P.warn, share: None, name: t.tx("Nenhum ajuste escolhido", "No tweak chosen"), line: t.tx("Abra o Avançado e escolha ao menos um", "Open Advanced and choose at least one"), tone: P.muted, mark: None, busy: false, tall: 66.0 }).clicked() {
            self.inside = true;
        }
        ui::grid(ui, 240.0, chosen.len(), |ui, n| {
            let id = chosen[n].as_str();
            let (icon, [name, gain, _]) = part(id);
            let (name, gain) = (t.tx(name[0], name[1]), t.tx(gain[0], gain[1]));
            // while it works, how it was before says nothing
            let how = s.steps.iter().find(|x| x.0 == id && self.asked.is_none()).map(|x| step(t, &x.1));
            let (tone, line, more) = how.unwrap_or((P.muted, gain, String::new()));
            let mut r = card(ui, &Card { icon, tint: ui::here(ui.ctx()).tint, share: None, name, line, tone, mark: None, busy: self.asked.is_some(), tall: 66.0 });
            if !more.is_empty() {
                r = r.on_hover_text(more);
            }
            self.inside |= r.clicked();
        });
    }

    fn game(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config) {
        group(ui, P.line, |ui| {
            group_head(ui, t.tx("O jogo", "The game"), "", |_| {});
            let (what, line) = if c.game.is_empty() {
                (t.tx("Nenhum escolhido", "None chosen").to_string(), t.tx("Escolha o .exe para o jogo ir na frente", "Choose its .exe for the game to go first").to_string())
            } else {
                (game(&c.game), Path::new(&c.game).parent().map_or(String::new(), |p| p.display().to_string()))
            };
            setting(ui, "Gamepad2", &what, &line, |ui| {
                if small(ui, if c.game.is_empty() { t.tx("Escolher", "Choose") } else { t.tx("Trocar", "Change") }, t.tx("O jogo", "The game")).clicked() {
                    self.pick.open(ui.ctx(), |d| d.add_filter("exe", &["exe"]).pick_file());
                }
                if !c.game.is_empty() && ui::icon_button(ui, "X", t.tx("Tirar o jogo", "Remove the game")).clicked() {
                    (c.game, c.auto) = (String::new(), false);
                }
            });
            let title = t.tx("Ligar sozinho", "Turn on by itself");
            setting(ui, "Wand", title, t.tx("Liga quando o jogo abre, desliga quando fecha", "On when the game opens, off when it closes"), |ui| {
                ui.add_enabled_ui(!c.game.is_empty(), |ui| ui::switch(ui, &mut c.auto, title).on_disabled_hover_text(t.tx("Escolha o jogo primeiro", "Choose the game first")));
            });
            if self.boot.is_some() || self.asking_boot.running() || self.setting_boot.running() {
                let title = t.tx("Iniciar com o Windows", "Start with Windows");
                setting(ui, "Power", title, t.tx("Isto só funciona com o DarkHub aberto", "This only works with DarkHub open"), |ui| match &mut self.boot {
                    Some(on) if !self.setting_boot.running() => if ui::switch(ui, on, title).changed() && let Some((_, set)) = sys::AUTOSTART.get() {
                        let on = *on;
                        self.setting_boot.start(ui.ctx(), move || set(on));
                    },
                    _ => _ = ui::spinner(ui),
                });
            }
        });
    }

    fn beside(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config, s: &State) {
        group(ui, P.line, |ui| {
            group_head(ui, t.tx("Enquanto joga", "While you play"), "", |_| {});
            let taken = s.hotkey_taken && !c.hotkey.is_empty();
            let title = t.tx("Atalho", "Shortcut");
            let help = if self.catching {
                t.tx("Aperte as teclas, como Ctrl + F9. Esc cancela", "Press the keys, like Ctrl + F9. Esc cancels")
            } else if taken {
                t.tx("Outro programa já usa este: escolha outro", "Another program uses this one: choose another")
            } else {
                t.tx("Liga e desliga de dentro do jogo", "On and off inside the game")
            };
            setting(ui, "Keyboard", title, help, |ui| {
                if self.catching {
                    let stop = small(ui, t.tx("Cancelar", "Cancel"), title).clicked();
                    ui::spinner(ui);
                    let keys = ui.input_mut(|i| {
                        let k = if i.key_pressed(Key::Escape) { Some(None) } else { pressed(i).map(Some) };
                        i.events.retain(|e| !matches!(e, egui::Event::Key { .. })); // they are not for the page
                        k
                    });
                    self.catching = !stop && keys.is_none();
                    if let Some(Some(k)) = keys {
                        c.hotkey = k;
                    }
                    return;
                }
                if small(ui, if c.hotkey.is_empty() { t.tx("Definir", "Set") } else { t.tx("Trocar", "Change") }, title).clicked() {
                    self.catching = true;
                }
                if !c.hotkey.is_empty() {
                    if ui::icon_button(ui, "X", t.tx("Tirar o atalho", "Remove the shortcut")).clicked() {
                        c.hotkey.clear();
                    }
                    ui::keys(ui, &c.hotkey);
                    if taken {
                        ui::icon(ui, "AlertTriangle", 15.0, P.warn);
                    }
                }
            });
            let title = t.tx("Painel no canto da tela", "Panel in the corner");
            setting(ui, "Gauge", title, t.tx("Ping, processador, memória e placa sobre o jogo", "Ping, processor, memory and card over the game"), |ui| ui::switch(ui, &mut c.widget, title));
            let title = t.tx("Avisar quando o ping subir", "Warn when the ping rises");
            setting(ui, "Bell", title, t.tx("Quando sobe de repente ou para de responder", "When it suddenly rises or stops answering"), |ui| ui::switch(ui, &mut c.shield, title));
        });
    }

    /// Every tweak with its switch, the details of the ping and the memory.
    fn one_by_one(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config, s: &State, other: bool) -> (Option<Order>, bool) {
        let (mut order, mut done) = (None, true);
        ui::set_here(ui.ctx(), ui::Here { icon: "Sliders", ..ui::here(ui.ctx()) });
        let back = inner(ui, t.tx("Voltar ao Ultra Low Latency", "Back to Ultra Low Latency"), t.tx("Avançado", "Advanced"), t.tx("Escolha o que liga junto. Os ajustes voltam ao que eram quando você desliga.", "Choose what turns on with it. The settings go back when you turn it off."), |ui| {
            if other && ui::go(ui, "Check", t.tx("Aplicar agora", "Apply now"), true).clicked() {
                order = Some(Order::On);
            }
            if c.advanced && ui::act(ui, "RotateCcw", t.tx("Voltar ao padrão", "Back to the default"), true).clicked() {
                (c.advanced, c.tweaks) = (false, preset());
            }
        });
        if back || goes_back(ui) {
            self.inside = false;
        }
        let chosen = c.chosen();
        group(ui, P.line, |ui| {
            group_head(ui, t.tx("O que liga junto", "What turns on with it"), t.tx("Os três primeiros servem para qualquer PC", "The first three are good for any PC"), |_| {});
            for (id, _, needs_game) in TWEAKS {
                let (icon, [name, gain, more]) = part(id);
                let title = t.tx(name[0], name[1]);
                let mut on = chosen.iter().any(|x| x == id);
                let moved = setting(ui, icon, title, t.tx(gain[0], gain[1]), |ui| {
                    let r = ui::switch(ui, &mut on, title).changed();
                    ui::tip(ui, t.tx(more[0], more[1]));
                    if needs_game && c.game.is_empty() {
                        ui::badge(ui, t.tx("Precisa do jogo", "Needs the game"), if on { P.warn } else { P.muted });
                    } else if let Some((_, how)) = s.steps.iter().find(|x| x.0 == id) {
                        let (tone, text, _) = step(t, how);
                        ui::badge(ui, text, tone);
                    }
                    r
                });
                if moved {
                    c.tweaks = TWEAKS.iter().map(|x| x.0).filter(|x| if *x == id { on } else { chosen.iter().any(|y| y == x) }).map(String::from).collect();
                    c.advanced = c.tweaks != preset();
                }
            }
        });
        group(ui, P.line, |ui| {
            group_head(ui, "Ping", "", |_| {});
            let title = t.tx("Servidor", "Server");
            let ok = valid_host(&c.ping_host);
            setting(ui, "Server", title, if ok { t.tx("Quem responde ao ping. Pode ser o do seu jogo", "Who answers the ping. It can be the one of your game") } else { t.tx("Escreva um endereço, como 1.1.1.1 ou google.com", "Write an address, like 1.1.1.1 or google.com") }, |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut c.ping_host).desired_width(170.0));
                r.widget_info(|| WidgetInfo::text_edit(true, title, c.ping_host.as_str(), ""));
                done &= ok && !r.has_focus();
            });
            let slide = |ui: &mut Ui, icon, title: &str, help: &str, v: &mut u32, range| setting(ui, icon, title, help, |ui| {
                ui.add(egui::Slider::new(v, range).suffix(" ms")).widget_info(|| WidgetInfo::labeled(Role::Slider, true, title));
            });
            slide(ui, "TrendingUp", t.tx("Quanto acima do normal é um pico", "How far above normal is a peak"), t.tx("O normal é o dos últimos minutos", "Normal is the one of the last minutes"), &mut c.shield_delta, 5..=300);
            slide(ui, "Filter", t.tx("Só avisar a partir de", "Only warn from"), t.tx("Abaixo disto não atrapalha o jogo", "Below this it does not disturb the game"), &mut c.shield_min, 10..=500);
            let title = t.tx("Tocar um som no aviso", "Play a sound with the warning");
            setting(ui, "Volume", title, "", |ui| ui::switch(ui, &mut c.shield_beep, title));
        });
        group(ui, P.line, |ui| {
            group_head(ui, t.tx("Memória", "Memory"), t.tx("O Windows já faz isso quando ela falta", "Windows already does this when it runs short"), |_| {});
            let title = t.tx("Limpar de tempos em tempos", "Clear every so often");
            setting(ui, "MemoryStick", title, t.tx("Pede de volta a memória parada de programas grandes que não estão em uso", "Takes back the idle memory of large programs that are not in use"), |ui| {
                let never = t.tx("Nunca", "Never");
                ui.add(egui::Slider::new(&mut c.clean_minutes, 0..=240).custom_formatter(move |v, _| if v < 1.0 { never.into() } else { format!("{v:.0} min") }).custom_parser(|s| s.trim_end_matches("min").trim().parse().ok())).widget_info(|| WidgetInfo::labeled(Role::Slider, true, title));
            });
            let title = t.tx("Também durante o jogo", "Also during the game");
            setting(ui, "Gamepad2", title, t.tx("Esses programas podem engasgar quando voltarem", "Those programs may stutter when they return"), |ui| ui::switch(ui, &mut c.clean_in_game, title));
            let title = t.tx("Limpar memória e DNS agora", "Clear memory and DNS now");
            let told = s.boost.map(|(dns, n)| {
                let d = if dns { t.tx("DNS limpo", "DNS cleared") } else { t.tx("O DNS não foi limpo", "The DNS was not cleared") };
                format!("{d}; {}", n.map_or(t.tx("memória não tocada durante o jogo", "memory left alone while playing").into(), |n| format!("{n} {}", t.tx("programas aliviados", "programs trimmed"))))
            });
            setting(ui, "Eraser", title, told.as_deref().unwrap_or(t.tx("Uma vez só", "Just once")), |ui| {
                if s.busy {
                    ui::spinner(ui);
                } else if small(ui, t.tx("Limpar", "Clear"), title).clicked() {
                    order = Some(Order::Boost);
                }
            });
        });
        (order, done)
    }

    /// Settings first, then the order: it must use the choice on the screen.
    fn send(&mut self, ctx: &egui::Context, c: Config, o: Option<Order>) {
        match &o {
            Some(Order::On) => self.asked = Some(true),
            Some(Order::Off(_)) => self.asked = Some(false),
            _ => {}
        }
        self.save.start(ctx, move || {
            let r = guard().set(c);
            if let Some(o) = o {
                guard().order(o);
            }
            r
        });
    }

    fn poll(&mut self, ctx: &egui::Context, t: &I18n) {
        if let Some(r) = self.save.poll() {
            self.error = match r {
                Ok(Ok(())) => String::new(),
                Ok(Err(e)) => format!("{} {e}", t.t("ull.page.err.saveConfig")),
                Err(()) => t.t("ull.page.err.saveConfig").into(),
            };
        }
        let Some((is, _)) = sys::AUTOSTART.get() else { return };
        if let Some(r) = self.setting_boot.poll() {
            self.looked = false; // as Windows really has it now
            if let Err(e) = r.unwrap_or_else(|()| Err(String::new())) {
                self.error = format!("{} {}", t.tx("Não deu para mudar a abertura com o Windows.", "Could not change opening with Windows."), reason(t, &e));
            }
        }
        if !self.looked && !self.asking_boot.running() && !self.setting_boot.running() {
            self.looked = true;
            self.asking_boot.start(ctx, *is);
        }
        if let Some(Ok(on)) = self.asking_boot.poll() {
            self.boot = on;
        }
    }

    fn config(&mut self) -> Config {
        self.c.take().unwrap_or_else(|| lock(&guard().config).clone())
    }
}

impl Page for LatencyPage {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (t, g, ctx) = (cx.t, guard(), ui.ctx().clone());
        g.watched.store(true, Relaxed);
        let _ = widget::SENSORS.set(cx.sensors.shared.clone()); // the same one every time
        self.poll(&ctx, t);
        let mut c = self.config();
        if let Some(p) = self.pick.poll() {
            c.game = p.display().to_string();
        }
        let s = lock(&g.state).clone();
        if !s.busy && !self.save.running() {
            self.asked = None;
        }
        let (order, done) = self.draw(ui, t, &cx.sensors.snapshot(), &mut c, &s);
        // dragging a slider would write the file on every step
        let change = done && !ctx.input(|i| i.pointer.any_down()) && !self.save.running() && c != *lock(&g.config);
        if order.is_some() || change {
            self.send(&ctx, c.clone(), order);
        }
        self.c = Some(c);
        // live numbers
        ctx.request_repaint_after(Duration::from_millis(if s.busy { 150 } else { 1000 }));
    }

    fn start(&mut self, _: &egui::Context) {
        self.started = true;
        guard().order(Order::Recover);
        widget::start();
    }

    fn hidden(&mut self, _: &mut Cx) {
        guard().watched.store(false, Relaxed);
        (self.catching, self.looked) = (false, false);
    }

    /// "advanced": the tweaks one by one.
    fn open_tab(&mut self, tab: &str) {
        match tab {
            // with a game, whatever program it waits for
            "now" => guard().order(Order::On),
            "off" => guard().order(Order::Off(true)),
            _ => self.inside = tab == "advanced",
        }
    }

    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        let s = lock(&guard().state);
        if !s.pending.is_empty() {
            return Some((t.tx("Falta devolver", "Not all given back").into(), P.warn));
        }
        s.on.then(|| (t.tx("Ligado", "On").into(), P.ok))
    }

    fn background(&self, t: &I18n) -> Option<Background> {
        let c = lock(&guard().config).clone();
        let on = lock(&guard().state).on;
        let line = if on {
            t.tx("Ligado agora. Tudo volta ao desligar.", "On now. Everything goes back when turned off.").into()
        } else if c.game.is_empty() {
            t.tx("Prepara o Windows para o jogo e depois desfaz.", "Readies Windows for the game, then undoes it.").into()
        } else {
            format!("{} {}.", t.tx("Liga sozinho quando abrir", "Turns on by itself when this opens:"), game(&c.game))
        };
        Some(Background { on: on || c.auto, line })
    }

    fn set_background(&mut self, on: bool, ctx: &egui::Context) {
        let mut c = self.config();
        let order = switched(&mut c, on);
        self.c = Some(c.clone());
        self.send(ctx, c, order);
    }

    /// Gives back what it changed. What does not fit in this time is given back by the next start.
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        if !std::mem::take(&mut self.started) {
            return None;
        }
        // asked for at once: the app gives everything that closes the same nine seconds
        let (tx, rx) = mpsc::channel();
        guard().order(Order::Close(tx));
        Some(Box::new(move || _ = rx.recv()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;
    use egui_kittest::{Harness, kittest::Queryable};

    /// The page with a state of its own: nothing here reaches the thread that changes Windows.
    #[derive(Default)]
    struct Bench {
        page: LatencyPage,
        c: Config,
        s: State,
        m: Snapshot,
        order: Option<Order>,
        done: bool,
    }
    fn harness(b: Bench, lang: Lang) -> Harness<'static, Bench> {
        let (t, mut ready) = (I18n::new(lang), false);
        let mut h = Harness::builder().with_size(vec2(1066.0, 900.0)).build_ui_state(
            move |ui, b: &mut Bench| {
                if !std::mem::replace(&mut ready, true) {
                    egui_extras::install_image_loaders(ui.ctx());
                    theme::install(ui.ctx());
                }
                ui::set_here(ui.ctx(), ui::Here { id: "ultra-latency", icon: "Flame", tint: P.violet });
                let (o, done) = b.page.draw(ui, &t, &b.m, &mut b.c, &b.s);
                b.done = done;
                if o.is_some() {
                    b.order = o;
                }
            },
            b,
        );
        h.run_steps(4);
        h
    }
    fn click(h: &mut Harness<Bench>, label: &str) {
        // the words beside a switch are the same as its name
        let switch = h.query_by_role_and_label(Role::Switch, label).map(|n| n.click()).is_some();
        if !switch {
            h.get_by_label(label).click();
        }
        h.run_steps(4);
    }

    #[test]
    fn the_big_switch_and_what_it_says() {
        let mut h = harness(Bench::default(), Lang::Pt);
        assert!(h.query_by_label("Desligado").is_some() && h.query_by_label("Mouse direto. O ponteiro segue a sua mão").is_some());
        click(&mut h, NAME);
        assert!(matches!(h.state_mut().order.take(), Some(Order::On)));
        // it moves at once and says so while Windows works
        h.state_mut().page.asked = Some(true);
        h.run_steps(2);
        assert!(h.query_by_label("Ligando").is_some());
        // it is on: each part says how it went
        let b = h.state_mut();
        b.page.asked = None;
        b.s = State { on: true, applied: preset(), steps: vec![("powerPlanHigh".into(), Step::Ok), ("processPriorityHigh".into(), Step::NeedsGame), ("disableMouseAcceleration".into(), Step::Failed("previous-restore-pending".into()))], ..Default::default() };
        h.run_steps(4);
        for text in ["Ligado", "Energia no máximo. Ligado", "Jogo na frente. Escolha o jogo aqui embaixo", "Mouse direto. Não deu certo"] {
            assert!(h.query_by_label(text).is_some(), "{text}");
        }
        assert!(h.query_by_label("Aplicar a nova escolha").is_none());
        click(&mut h, NAME);
        assert!(matches!(h.state_mut().order.take(), Some(Order::Off(true))));
        // another game while it is on has to be applied
        h.state_mut().c.game = r"C:\Games\Outro\outro.exe".into();
        h.run_steps(2);
        click(&mut h, "Aplicar a nova escolha");
        assert!(matches!(h.state_mut().order.take(), Some(Order::On)));
    }

    #[test]
    fn choosing_one_by_one_and_going_back() {
        let mut h = harness(Bench::default(), Lang::En);
        click(&mut h, "Advanced");
        click(&mut h, "Cloudflare DNS");
        assert_eq!(h.state().c.tweaks, ["powerPlanHigh", "processPriorityHigh", "disableMouseAcceleration", "dnsCloudflare"]);
        assert!(h.state().c.advanced && h.state().done);
        click(&mut h, "Back to the default");
        assert_eq!((h.state().c.chosen(), h.state().c.advanced), (preset(), false));
        // off and on again is the default, not a choice
        click(&mut h, "Direct mouse");
        assert!(h.state().c.advanced && h.state().c.chosen().len() == 2);
        click(&mut h, "Direct mouse");
        assert!(!h.state().c.advanced);
        h.state_mut().c.ping_host = "-x".into();
        h.run_steps(2);
        assert!(!h.state().done, "a wrong address is not saved");
        h.key_press(Key::Escape);
        h.run_steps(4);
        assert!(h.query_by_label("Off").is_some());
    }

    #[test]
    fn a_shortcut_is_what_was_pressed() {
        let mut h = harness(Bench::default(), Lang::Pt);
        click(&mut h, "Definir: Atalho");
        h.key_press(Key::K);
        h.run_steps(2);
        assert!(h.state().page.catching && h.state().c.hotkey.is_empty(), "a letter alone would be taken from every program");
        h.key_press_modifiers(egui::Modifiers { shift: true, ..egui::Modifiers::CTRL }, Key::F9);
        h.run_steps(4);
        assert_eq!((h.state().c.hotkey.as_str(), h.state().page.catching), ("Ctrl+Shift+F9", false));
        click(&mut h, "Tirar o atalho");
        click(&mut h, "Definir: Atalho");
        h.key_press(Key::Escape);
        h.run_steps(4);
        assert!(!h.state().page.catching && h.state().c.hotkey.is_empty());
    }

    #[test]
    fn the_switch_of_the_background_list() {
        let mut c = Config::default();
        assert!(matches!(switched(&mut c, true), Some(Order::On)) && !c.auto);
        c.game = r"C:\g\a.exe".into();
        assert!(switched(&mut c, true).is_none() && c.auto, "with a game it waits for it");
        assert!(matches!(switched(&mut c, false), Some(Order::Off(true))) && !c.auto);
    }

    #[test]
    fn every_part_has_its_words() {
        let mut names: Vec<_> = TWEAKS.iter().map(|x| part(x.0)).collect();
        assert!(names.iter().all(|(icon, words)| ui::has_icon(icon) && words.iter().flatten().all(|w| !w.is_empty())));
        names.sort_by_key(|n| n.1[0]);
        names.dedup_by_key(|n| n.1[0]);
        assert_eq!(names.len(), TWEAKS.len());
        assert_eq!((game(r"C:\Jogos\CS 2\cs2.exe"), game("")), ("cs2".into(), String::new()));
    }
}
