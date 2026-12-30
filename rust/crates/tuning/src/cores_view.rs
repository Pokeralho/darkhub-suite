//! "Cores per game": the processor drawn by its groups, and what each game may use of it.
use crate::cores::{Engine, State};
use crate::cpu::{Choice, Cpu, Why};
use crate::games::{self, Game, No};
use crate::page::{Base, named, small};
use crate::priority::Now;
use dh_core::i18n::I18n;
use dh_core::motion;
use dh_core::theme::{self, P, part};
use dh_core::ui::{self, Ask};
use eframe::egui::{Align2, Color32, Label, Rect, RichText, Role, Sense, Stroke, StrokeKind, Ui, ViewportId, WidgetInfo, pos2, vec2};
use std::sync::Arc;

#[derive(Default)]
pub struct View {
    /// The choice that is lit on the drawing; `None`: the recommended one.
    seen: Option<Choice>,
    find: String,
    all: bool,
    choose: Ask<std::path::PathBuf>,
    refused: Option<No>,
    /// The program that asks for the priority of Windows.
    asking: Option<String>,
    /// The list has to be read again.
    pub again: bool,
}

fn name(t: &I18n, cpu: &Cpu, c: Choice) -> &'static str {
    match c {
        Choice::All => t.tx("O Windows decide", "Windows decides"),
        Choice::Fast => t.tx("Só os núcleos rápidos", "Fast cores only"),
        Choice::Stacked => t.tx("O CCD com 3D V-Cache", "The CCD with 3D V-Cache"),
        Choice::OneBlock if cpu.choices().contains(&Choice::Stacked) => t.tx("O CCD de clock maior", "The CCD with higher clocks"),
        Choice::OneBlock => t.tx("Um CCD só", "One CCD only"),
        Choice::OnePerCore => t.tx("Um thread por núcleo", "One thread per core"),
    }
}
/// When it helps, and when it does not.
fn when(t: &I18n, cpu: &Cpu, c: Choice) -> String {
    let s = match c {
        Choice::All => t.tx("O jogo usa o que precisar. É o certo para a maioria dos jogos.", "The game uses what it needs. It is right for most games."),
        Choice::Fast => t.tx("Ajuda um jogo antigo que cai nos núcleos eficientes e engasga. Jogos novos usam todos e podem perder FPS.", "Helps an old game that lands on the efficient cores and stutters. New games use all of them and may lose FPS."),
        Choice::Stacked => t.tx("O cache maior ajuda a maioria dos jogos. O Windows já tenta fazer isso quando reconhece o jogo; aqui a preferência é sua.", "The larger cache helps most games. Windows already tries to do this when it recognizes the game; here the preference is yours."),
        Choice::OneBlock if cpu.choices().contains(&Choice::Stacked) => t.tx("Para os poucos jogos que preferem clock a cache, como alguns competitivos antigos. Meça os dois.", "For the few games that prefer clock to cache, such as some old competitive ones. Measure both."),
        Choice::OneBlock => t.tx("Evita a troca lenta de dados entre CCDs. Bom para jogos que usam até {n} núcleos; os que usam mais podem perder FPS.", "Avoids the slow exchange of data between CCDs. Good for games that use up to {n} cores; the ones that use more may lose FPS."),
        Choice::OnePerCore => t.tx("Ajuda poucos jogos antigos que engasgam com dois threads no mesmo núcleo. Os que usam muitos threads perdem FPS.", "Helps a few old games that stutter with two threads on the same core. The ones that use many threads lose FPS."),
    };
    s.replace("{n}", &in_block(cpu))
}
/// Cores of the largest block.
fn in_block(cpu: &Cpu) -> String {
    cpu.blocks.iter().map(|b| b.cores).max().unwrap_or(0).to_string()
}
fn why(t: &I18n, cpu: &Cpu, w: Why) -> String {
    match w {
        Why::Even => t.tx("O Windows já faz certo aqui: os núcleos são iguais e dividem o mesmo cache.", "Windows already does it right here: the cores are equal and share the same cache.").into(),
        Why::Hybrid => t.tx("O Windows já faz certo aqui: ele põe o jogo nos núcleos rápidos. Mude só um jogo antigo que engasgue.", "Windows already does it right here: it puts the game on the fast cores. Change only an old game that stutters.").into(),
        Why::Stacked => t.tx("Recomendado para jogos: o CCD com 3D V-Cache.", "Recommended for games: the CCD with 3D V-Cache.").into(),
        Why::TwoBlocks => t.tx("Recomendado para jogos que usam até {n} núcleos: um CCD só. Os outros, deixe com o Windows.", "Recommended for games that use up to {n} cores: one CCD only. Leave the others to Windows.").replace("{n}", &in_block(cpu)),
        Why::SmallBlocks => t.tx("Deixe com o Windows: cada grupo tem só {n} núcleos, pouco para um jogo de hoje.", "Leave it to Windows: each group has only {n} cores, too few for a game of today.").replace("{n}", &in_block(cpu)),
    }
}

/// Cores of one block and one kind.
struct Group {
    title: String,
    tint: Color32,
    cores: Vec<usize>,
}
fn groups(t: &I18n, cpu: &Cpu) -> Vec<Group> {
    let mut l: Vec<Group> = vec![];
    for (n, b) in cpu.blocks.iter().enumerate() {
        let mut classes: Vec<u8> = cpu.cores.iter().filter(|c| c.block == n).map(|c| c.class).collect();
        classes.sort_unstable_by(|a, b| b.cmp(a));
        classes.dedup();
        for class in classes {
            let kind = match (cpu.hybrid(), class == cpu.top(), b.mb) {
                (true, true, _) => t.tx("Rápidos", "Fast"),
                (true, false, 0) => t.tx("De baixo consumo", "Low power"),
                (true, false, _) => t.tx("Eficientes", "Efficient"),
                _ => "",
            };
            let cache = if b.stacked { format!("3D V-Cache {} MB", b.mb) } else { format!("L3 {} MB", b.mb) };
            let title = match (kind, cpu.blocks.len()) {
                ("", 1) => cache,
                ("", _) => format!("CCD {}  ·  {cache}", n + 1),
                (k, _) => k.into(),
            };
            let tint = if b.stacked { P.violet } else if class == cpu.top() { part::cpu() } else { P.teal };
            l.push(Group { title, tint, cores: (0..cpu.cores.len()).filter(|c| cpu.cores[*c].block == n && cpu.cores[*c].class == class).collect() });
        }
    }
    l
}
/// The processor from above: a square for each core with its threads in it, lit when the choice uses it.
fn draw(ui: &mut Ui, t: &I18n, cpu: &Cpu, choice: Choice) {
    const SIDE: f32 = 34.0;
    const GAP: f32 = 5.0;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
        for (n, g) in groups(t, cpu).iter().enumerate() {
            let per = if g.cores.len() > 12 { 8 } else { g.cores.len().min(8) };
            let lines = g.cores.len().div_ceil(per.max(1));
            let title = ui.painter().layout_no_wrap(g.title.clone(), theme::medium(11.5), g.tint);
            let wide = (per as f32 * (SIDE + GAP) - GAP).max(title.size().x);
            let (r, resp) = ui.allocate_exact_size(vec2(wide + 24.0, lines as f32 * (SIDE + GAP) - GAP + 42.0), Sense::hover());
            let used = g.cores.iter().filter(|c| cpu.uses(&cpu.cores[**c], choice)).count();
            resp.widget_info(|| WidgetInfo::labeled(Role::Image, true, t.tx("{g}: {n} de {m} núcleos em uso", "{g}: {n} of {m} cores in use").replace("{g}", &g.title).replace("{n}", &used.to_string()).replace("{m}", &g.cores.len().to_string())));
            let p = ui.painter();
            p.rect(r, 10.0, P.bg, Stroke::new(1.0, P.line), StrokeKind::Inside);
            p.galley(r.min + vec2(12.0, 10.0), title, g.tint);
            for (k, c) in g.cores.iter().enumerate() {
                let core = &cpu.cores[*c];
                let at = r.min + vec2(12.0 + (k % per) as f32 * (SIDE + GAP), 32.0 + (k / per) as f32 * (SIDE + GAP));
                let b = Rect::from_min_size(at, vec2(SIDE, SIDE));
                let lit = motion::on(ui.ctx(), ui.scope_id().with(("core", n, c)), cpu.uses(core, choice), motion::BASE);
                p.rect(b, 7.0, P.card.lerp_to_gamma(g.tint.gamma_multiply(0.26), lit), Stroke::new(1.0, P.line.lerp_to_gamma(g.tint, lit)), StrokeKind::Inside);
                p.text(b.center() - vec2(0.0, 5.0), Align2::CENTER_CENTER, (c + 1).to_string(), theme::mono(12.0), P.muted.lerp_to_gamma(P.strong, lit));
                // its threads
                let many = core.threads.len();
                for i in 0..many {
                    let on = lit > 0.5 && (choice != Choice::OnePerCore || i == 0);
                    let x = b.center().x + (i as f32 - (many as f32 - 1.0) / 2.0) * 9.0;
                    p.circle(pos2(x, b.bottom() - 8.0), 2.5, if on { g.tint } else { Color32::TRANSPARENT }, Stroke::new(1.0, if on { g.tint } else { P.muted }));
                }
            }
        }
    });
}

/// The program that the person picked, as a game.
fn picked(p: &std::path::Path) -> Result<Game, No> {
    let exe = p.to_string_lossy().into_owned();
    match games::refused(&exe) {
        Some(no) => Err(no),
        None => Ok(Game { name: p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), exe, ..Default::default() }),
    }
}

impl View {
    /// Answers with the program whose priority changes, and to what.
    pub fn show(&mut self, ui: &mut Ui, t: &I18n, base: &Base, engine: &Arc<Engine>, busy: bool) -> Option<(String, bool)> {
        let (cpu, ctx) = (&base.cpu, ui.ctx().clone());
        let wake = || {
            let ctx = ctx.clone();
            move || ctx.request_repaint_of(ViewportId::ROOT)
        };
        let (choices, (best, reason)) = (cpu.choices(), cpu.advice());
        let seen = self.seen.filter(|c| choices.contains(c)).unwrap_or(best);
        ui::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui::glyph(ui, "Cpu", part::cpu(), 40.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(RichText::new(&cpu.name).font(theme::display(17.0)).color(P.strong));
                    small(ui, &t.tx("{n} núcleos, {m} threads", "{n} cores, {m} threads").replace("{n}", &cpu.cores.len().to_string()).replace("{m}", &cpu.threads().to_string()), P.muted);
                });
            });
            ui.add_space(8.0);
            draw(ui, t, cpu, seen);
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui::icon(ui, if best == Choice::All { "CheckCircle" } else { "Target" }, 16.0, P.ok);
                small(ui, &why(t, cpu, reason), P.text);
            });
            if choices.len() > 1 {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    for c in &choices {
                        if ui::pick(ui, *c == seen, name(t, cpu, *c)).clicked() {
                            self.seen = Some(*c);
                        }
                    }
                });
                small(ui, &when(t, cpu, seen), P.soft);
            }
        });
        ui.add_space(12.0);

        ui.horizontal(|ui| {
            ui::section(ui, t.tx("Seus jogos", "Your games"));
            ui::at_right(ui, |ui| {
                if ui::act(ui, "Plus", t.tx("Escolher um programa", "Choose a program"), !self.choose.running()).clicked() {
                    self.choose.open(&ctx, |d| d.add_filter("exe", &["exe"]).pick_file());
                }
                if base.games.len() > 8 {
                    ui::search(ui, &mut self.find, t.tx("Procurar jogo", "Find a game"), 180.0);
                }
            });
        });
        small(ui, t.tx("É uma preferência, não uma trava: o Windows ainda pode usar outro núcleo. Vale enquanto o DarkHub estiver aberto e entra em até 3 segundos depois que o jogo abre.", "It is a preference, not a lock: Windows may still use another core. It holds while DarkHub is open and starts within 3 seconds of the game opening."), P.muted);
        if let Some(p) = self.choose.poll() {
            match picked(&p) {
                Ok(g) => {
                    let mut c = engine.config();
                    if !c.chosen.iter().any(|x| x.exe.eq_ignore_ascii_case(&g.exe)) {
                        c.chosen.push(g);
                    }
                    engine.set(c, wake());
                    (self.refused, self.again) = (None, true);
                }
                Err(no) => self.refused = Some(no),
            }
        }
        if let Some(no) = self.refused {
            ui::notice(ui, P.warn, match no {
                No::Windows => t.tx("Esse programa é do Windows ou tem o nome de um. O DarkHub não mexe nele.", "That program belongs to Windows or has the name of one. DarkHub does not touch it."),
                No::NotAProgram => t.tx("Escolha o arquivo .exe do jogo.", "Choose the .exe file of the game."),
            });
        }
        let config = engine.config();
        if !config.on && !config.rules.is_empty() {
            ui::notice(ui, P.warn, t.tx("As escolhas de núcleos estão pausadas em Configurações, em Segundo plano.", "The core choices are paused in Settings, under Background."));
        }
        ui.add_space(6.0);
        if base.games.is_empty() {
            ui::empty(ui, "Gamepad2", t.tx("Nenhum jogo ainda", "No games yet"), t.tx("Adicione jogos à Biblioteca ou escolha um programa acima.", "Add games to the Library or choose a program above."), |_| {});
        }
        let find = dh_core::nav::plain(&self.find);
        // the ones that already have something chosen come first
        let mut l: Vec<_> = base.games.iter().filter(|(g, _)| find.is_empty() || dh_core::nav::plain(&g.name).contains(&find)).collect();
        l.sort_by_key(|(g, p)| config.rule(&g.exe).is_none() && *p == Now::Off);
        const FIRST: usize = 12;
        let shown = if self.all || !find.is_empty() { l.len() } else { FIRST };
        let mut todo = None;
        for (g, priority) in l.iter().take(shown) {
            let guarded = g.guarded == Some(true);
            let now = config.rule(&g.exe).map_or(Choice::All, |r| r.choice);
            ui::row(ui, ("game", &g.exe), &g.name, false, 58.0, |ui| {
                ui::glyph(ui, "Gamepad2", if now == Choice::All && *priority == Now::Off { P.muted } else { part::cpu() }, 34.0);
                ui.add_space(4.0);
                let (line, color) = line(t, cpu, g, now, *priority, engine.state(&g.exe));
                let mine = config.chosen.iter().any(|x| x.exe.eq_ignore_ascii_case(&g.exe));
                let wide = (ui.available_width() - if mine { 412.0 } else { 372.0 }).max(120.0);
                ui.allocate_ui(vec2(wide, 40.0), |ui| ui.vertical(|ui| {
                    ui.set_width(wide);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add(Label::new(RichText::new(&g.name).font(theme::medium(13.5)).color(P.strong)).truncate());
                    ui.add(Label::new(RichText::new(&line).size(12.0).color(color)).truncate()).on_hover_text(line);
                }));
                ui::at_right(ui, |ui| {
                    // chosen by mistake, or not used any more
                    if mine && ui::icon_button(ui, "X", &t.tx("Tirar da lista: {n}", "Take off the list: {n}").replace("{n}", &g.name)).clicked() {
                        let mut n = config.clone();
                        n.forget(&g.exe);
                        engine.set(n, wake());
                        self.again = true;
                    }
                    if guarded {
                        ui::badge(ui, t.tx("Não mexe", "Left alone"), P.soft);
                        // turned on before the anti-cheat came: it can still be turned off
                        if *priority != Now::On {
                            return;
                        }
                        ui.add_space(6.0);
                    }
                    let mut on = *priority != Now::Off;
                    let theirs = *priority == Now::Theirs;
                    let tip = if theirs { t.tx("Já estava ligada antes do DarkHub, então ele não desliga.", "It was on before DarkHub, so it does not turn it off.") } else { t.tx("O Windows abre o jogo com prioridade alta de processador, mesmo com o DarkHub fechado.", "Windows opens the game with high processor priority, even with DarkHub closed.") };
                    let changed = ui.add_enabled_ui(!busy && !theirs, |ui| ui::switch(ui, &mut on, &t.tx("Prioridade alta para {n}", "High priority for {n}").replace("{n}", &g.name)).on_hover_text(tip).on_disabled_hover_text(tip).changed()).inner;
                    ui.label(RichText::new(t.tx("Prioridade alta", "High priority")).size(12.0).color(P.soft)).on_hover_text(tip);
                    if changed {
                        if on { self.asking = Some(g.exe.clone()) } else { todo = Some((g.exe.clone(), false)) }
                    }
                    if choices.len() > 1 && !guarded {
                        ui.add_space(6.0);
                        let mut c = now;
                        let list = ui::combo(("cores", &g.exe)).selected_text(name(t, cpu, now)).width(186.0).show_ui(ui, |ui| {
                            for x in &choices {
                                let text = if *x == best && best != Choice::All { format!("{}  ({})", name(t, cpu, *x), t.tx("recomendado", "recommended")) } else { name(t, cpu, *x).into() };
                                ui::choice(ui, &mut c, *x, text);
                            }
                        });
                        named(&list.response, &t.tx("Núcleos para {n}: {c}", "Cores for {n}: {c}").replace("{n}", &g.name).replace("{c}", name(t, cpu, now)));
                        if c != now {
                            self.seen = Some(c);
                            let mut n = config.clone();
                            n.set(g, c);
                            engine.set(n, wake());
                        }
                    }
                });
            });
        }
        if l.len() > shown && ui::more(ui, &t.tx("Mostrar todos ({n})", "Show all ({n})").replace("{n}", &l.len().to_string())).clicked() {
            self.all = true;
        }
        for n in base.left.iter().filter(|n| find.is_empty() || dh_core::nav::plain(n).contains(&find)) {
            ui::row(ui, ("left", n), n, false, 58.0, |ui| {
                ui::glyph(ui, "Gamepad2", P.muted, 34.0);
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(RichText::new(n).font(theme::medium(13.5)).color(P.strong));
                    small(ui, t.tx("Não está mais na lista, e a prioridade alta continua ligada", "It is not in the list any more, and the high priority is still on"), P.warn);
                });
                ui::at_right(ui, |ui| {
                    let mut on = true;
                    if ui.add_enabled_ui(!busy, |ui| ui::switch(ui, &mut on, &t.tx("Prioridade alta para {n}", "High priority for {n}").replace("{n}", n)).changed()).inner {
                        // only the name counts for Windows
                        todo = Some((format!(r"C:\{n}"), false));
                    }
                    ui.label(RichText::new(t.tx("Prioridade alta", "High priority")).size(12.0).color(P.soft));
                });
            });
        }
        if let Some(exe) = &self.asking {
            let file = games::file_name(exe);
            let text = t.tx("O Windows vai abrir qualquer programa chamado {n} com prioridade alta de processador, também com o DarkHub fechado. Ajuda quando há outros programas pesados abertos; sozinho, o jogo não ganha nada. Desligar aqui apaga o que foi escrito.", "Windows will open any program called {n} with high processor priority, also with DarkHub closed. It helps when other heavy programs are open; alone, the game gains nothing. Turning it off here removes what was written.").replace("{n}", file);
            if let Some(yes) = ask(&ctx, t, t.tx("Dar prioridade alta?", "Give high priority?"), t.tx("Ligar", "Turn on"), |ui| small(ui, &text, P.text)) {
                if yes {
                    todo = Some((exe.clone(), true));
                }
                self.asking = None;
            }
        }
        todo
    }
}
/// What is happening with the game, in one line.
fn line(t: &I18n, cpu: &Cpu, g: &Game, now: Choice, p: Now, s: Option<State>) -> (String, Color32) {
    if g.guarded == Some(true) || s == Some(State::Guarded) {
        return (t.tx("Tem anti-cheat: mexer no processo pode dar banimento", "Has an anti-cheat: touching the process can get you banned").into(), P.warn);
    }
    match s {
        Some(State::Set) => (t.tx("Aberto agora, com a preferência aplicada", "Open now, with the preference applied").into(), P.ok),
        Some(State::Own) => (t.tx("O próprio jogo escolheu os núcleos, então o DarkHub não mexe", "The game chose its own cores, so DarkHub leaves it").into(), P.warn),
        Some(State::Failed(e)) => (t.tx("O Windows não aceitou: {e}", "Windows did not accept it: {e}").replace("{e}", e.trim()), P.bad),
        _ if now != Choice::All && !cpu.choices().contains(&now) => (t.tx("A escolha era de outro processador e não vale neste", "The choice was for another processor and does not count on this one").into(), P.warn),
        _ if p == Now::Theirs => (t.tx("{n}  ·  a prioridade já estava alta antes do DarkHub", "{n}  ·  the priority was already high before DarkHub").replace("{n}", games::file_name(&g.exe)), P.muted),
        _ => (games::file_name(&g.exe).into(), P.muted),
    }
}

/// A question about something that goes back: the yes is not red.
pub fn ask(ctx: &eframe::egui::Context, t: &I18n, question: &str, action: &str, add: impl FnOnce(&mut Ui)) -> Option<bool> {
    let m = ui::modal(ctx, eframe::egui::Id::unique(("tuning-ask", question))).show(ctx, |ui| {
        ui.set_width(460.0);
        ui::section(ui, question);
        add(ui);
        ui.add_space(10.0);
        ui.horizontal(|ui| (ui::primary(ui, action, true).clicked(), ui::button(ui, t.tx("Cancelar", "Cancel"), true).clicked())).inner
    });
    let (yes, no) = m.inner;
    if yes { Some(true) } else { (no || m.should_close()).then_some(false) }
}
