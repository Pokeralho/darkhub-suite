use crate::latency::{Config, Order, State, Step, TWEAKS, guard, lock, parse_hotkey, valid_host};
use crate::work::why;
use crate::widget;
use dh_core::i18n::I18n;
use dh_core::theme::P;
use dh_core::ui::{self, Job};
use dh_core::{Cx, Page, sys};
use eframe::egui::{self, RichText, Ui};
use std::sync::atomic::Ordering;
use std::time::Duration;

#[derive(Default)]
pub struct LatencyPage {
    /// What the user is editing; it follows the stored settings.
    c: Option<Config>,
    save: Job<Result<(), String>>,
    pick: Job<Option<String>>,
    error: String,
    /// Only the real app gives things back at the end; pictures and tests never started anything.
    started: bool,
}

/// Name and what it does.
fn tweak(id: &str, t: &I18n) -> (&'static str, &'static str) {
    let en = t.lang == dh_core::i18n::Lang::En;
    let v = match id {
        "powerPlanHigh" => ["Plano de energia de alto desempenho", "Mantém o plano atual se ele já for dessa família.", "High performance power plan", "Keeps the current plan when it is already of that family."],
        "processPriorityHigh" => ["Prioridade alta para o jogo", "Aplicada quando o jogo abre e devolvida ao desligar.", "High priority for the game", "Set when the game opens and given back when turned off."],
        "disableMouseAcceleration" => ["Mouse sem aceleração", "O ponteiro anda sempre na mesma proporção da mão.", "Mouse without acceleration", "The pointer always moves in proportion to your hand."],
        "timerResolution05" => ["Relógio do Windows em 0,5 ms", "Vale para o DarkHub; para o jogo também, só com \"Timer global\" ativo no Otimizador.", "Windows timer at 0.5 ms", "Counts for DarkHub; for the game too only with \"Global timer\" on in the Optimizer."],
        "disableFullscreenOptimizations" => ["Sem otimizações de tela cheia no jogo", "Usa a tela cheia exclusiva em jogos que ainda têm esse modo.", "No fullscreen optimizations in the game", "Uses exclusive fullscreen in games that still have it."],
        "gpuHighPerformance" => ["Jogo na placa de vídeo mais forte", "Só faz diferença em PCs com duas placas de vídeo.", "Game on the strongest graphics card", "Only matters on PCs with two graphics cards."],
        "qosForExe" => ["Marcar os pacotes do jogo como prioritários (QoS)", "Só ajuda se o seu roteador respeitar essa marca.", "Mark the game's packets as priority (QoS)", "Only helps when your router honours the mark."],
        "disableNagle" => ["Enviar pacotes pequenos sem esperar (Nagle)", "", "Send small packets without waiting (Nagle)", ""],
        "tcpStack" => ["Entregar cada pacote de rede sem agrupar", "Desliga recursos do Windows que juntam e marcam pacotes TCP. Pode reduzir a velocidade máxima de download.", "Deliver each network packet without grouping", "Turns off Windows features that join and mark TCP packets. May lower the top download speed."],
        "dnsCloudflare" => ["Usar o DNS da Cloudflare", "Troca os servidores DNS enquanto estiver ligado.", "Use Cloudflare DNS", "Changes the DNS servers while it is on."],
        _ => ["Fechar programas de fundo do Windows", "Fecha OneDrive, Game Bar e Pesquisa. Eles não são reabertos ao desligar.", "Close Windows background programs", "Closes OneDrive, Game Bar and Search. They are not reopened when turned off."],
    };
    if en { (v[2], v[3]) } else { (v[0], v[1]) }
}

fn step_text(t: &I18n, s: &Step) -> (egui::Color32, String) {
    match s {
        Step::Ok => (P.ok, t.t("ull.page.status.ok").into()),
        Step::Limited(r) => (P.warn, format!("{}: {}", t.t("ull.page.status.limited"), t.t(&format!("ull.page.reason.{r}")))),
        Step::Waiting => (P.muted, t.t("ull.page.reason.waiting-for-game").into()),
        Step::NeedsGame => (P.warn, t.tx("escolha o jogo abaixo para este valer", "choose the game below for this one to count").into()),
        Step::Failed(e) if e == "previous-restore-pending" => (P.warn, t.t("ull.page.reason.previous-restore-pending").into()),
        Step::Failed(e) => (P.bad, format!("{}: {}", t.t("ull.page.status.failed"), why(t, e))),
    }
}

impl LatencyPage {
    fn view(&mut self, ui: &mut Ui, t: &I18n, s: &State, order: &mut Option<Order>) {
        let ctx = ui.ctx().clone();
        let Some(c) = &mut self.c else { return };
        let before = c.clone();
        let mut done = true; // a text still being typed is not saved
        ui::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if s.on {
                    if ui::button(ui, t.t("ull.page.btn.disable"), !s.busy).clicked() {
                        *order = Some(Order::Off(true));
                    }
                } else if ui::primary(ui, t.t("ull.page.btn.enable"), !s.busy).clicked() {
                    *order = Some(Order::On);
                }
                if s.on && (s.applied != c.chosen() || s.applied_game != c.game) && ui::primary(ui, t.tx("Aplicar a nova escolha", "Apply the new choice"), !s.busy).clicked() {
                    *order = Some(Order::On);
                }
                ui.label(RichText::new(t.t(if s.on { "ull.page.stateOn" } else { "ull.page.stateOff" })).color(if s.on { P.ok } else { P.muted }));
                if s.busy {
                    dh_core::ui::spinner(ui);
                    ui.label(RichText::new(t.tx("Falando com o Windows; pode levar até um minuto.", "Talking to Windows; this can take up to a minute.")).color(P.muted));
                }
                if let Some((_, name)) = &s.game {
                    ui.label(RichText::new(format!("{}: {name}", t.t("ull.page.game"))).color(P.soft));
                }
            });
            if !c.advanced {
                ui::help(ui, t.t("ull.page.stablePresetNote"));
            }
            for (id, step) in &s.steps {
                let (color, text) = step_text(t, step);
                ui.horizontal_wrapped(|ui| {
                    ui.label(tweak(id, t).0);
                    ui.label(RichText::new(text).color(color));
                });
            }
        });
        if !s.pending.is_empty() {
            ui::notice(ui, P.warn, &format!("{}\n{}{}", t.t("ull.page.restore.title"), t.t("ull.page.restore.body"), s.pending.iter().map(|(id, e)| format!("\n· {}: {}", tweak(id, t).0, why(t, e))).collect::<String>()));
            if ui::button(ui, t.t("ull.page.restore.retry"), !s.busy && !s.on).clicked() {
                *order = Some(Order::Restore);
            }
        }
        ui::card(ui, |ui| {
            ui::section(ui, t.t("ull.page.game"));
            if let Some(Ok(Some(p))) = self.pick.poll() {
                c.game = p;
            }
            ui.horizontal_wrapped(|ui| {
                let l = ui.label(t.t("ull.page.exe.label"));
                let r = ui.add(egui::TextEdit::singleline(&mut c.game).desired_width(460.0)).labelled_by(l.id);
                done &= !r.has_focus();
                if ui::button(ui, t.t("ull.page.exe.pick"), !self.pick.running()).clicked() {
                    self.pick.start(&ctx, || rfd::FileDialog::new().add_filter("exe", &["exe"]).pick_file().map(|p| p.display().to_string()));
                }
            });
            ui.add_enabled(!c.game.is_empty(), dh_core::ui::Check::new(&mut c.auto, t.t("ull.page.auto.label"))).on_hover_text(t.t("ull.page.auto.outputBody"));
        });
        ui::card(ui, |ui| {
            dh_core::ui::check(ui, &mut c.advanced, t.tx("Escolher os ajustes um a um", "Choose the tweaks one by one"));
            if c.advanced {
                for (id, _, needs_game, admin) in TWEAKS {
                    let (name, desc) = tweak(id, t);
                    let mut on = c.tweaks.iter().any(|x| x == id);
                    if dh_core::ui::check(ui, &mut on, name).changed() {
                        c.tweaks = TWEAKS.iter().map(|x| x.0).filter(|x| if *x == id { on } else { c.tweaks.iter().any(|y| y == x) }).map(String::from).collect();
                    }
                    let mut help = desc.to_string();
                    if needs_game {
                        help += t.tx(" Precisa do jogo escolhido.", " Needs the game chosen.");
                    }
                    if admin && !sys::elevated() {
                        help += t.tx(" Precisa de administrador.", " Needs administrator.");
                    }
                    ui.indent(id, |ui| ui::help(ui, &help));
                }
            }
        });
        ui::card(ui, |ui| {
            ui::section(ui, t.tx("Acompanhar", "Keep an eye on it"));
            ui.horizontal_wrapped(|ui| {
                let l = ui.label(t.tx("Atalho para ligar e desligar", "Shortcut to turn on and off"));
                let r = ui.add(egui::TextEdit::singleline(&mut c.hotkey).desired_width(130.0).hint_text("Ctrl+F1")).labelled_by(l.id).on_hover_text(t.t("ull.page.hotkey.usageBody"));
                done &= !r.has_focus();
                if !c.hotkey.is_empty() && parse_hotkey(&c.hotkey).is_none() {
                    done = false;
                    ui.label(RichText::new(t.t("ull.page.hotkey.needModifier")).color(P.warn));
                } else if s.hotkey_taken {
                    ui.label(RichText::new(t.tx("Outro programa já usa este atalho.", "Another program already uses this shortcut.")).color(P.warn));
                }
            });
            ui.horizontal_wrapped(|ui| {
                let l = ui.label(t.tx("Servidor do ping", "Ping server"));
                let r = ui.add(egui::TextEdit::singleline(&mut c.ping_host).desired_width(180.0)).labelled_by(l.id);
                done &= !r.has_focus();
                if !valid_host(&c.ping_host) {
                    done = false;
                    ui.label(RichText::new(t.t("ull.page.ping.inputBody")).color(P.warn));
                }
            });
            dh_core::ui::check(ui, &mut c.widget, t.tx("Painel pequeno no canto da tela", "Small panel in the corner of the screen")).on_hover_text(t.t("ull.page.widget.desc"));
            dh_core::ui::check(ui, &mut c.shield, t.tx("Avisar quando o ping subir de repente", "Warn when the ping suddenly rises")).on_hover_text(t.t("ull.page.shield.desc"));
            if c.shield {
                ui.horizontal_wrapped(|ui| {
                    ui.add(egui::Slider::new(&mut c.shield_delta, 5..=300).text(t.t("ull.page.shield.delta")));
                    ui.add(egui::Slider::new(&mut c.shield_min, 10..=500).text(t.t("ull.page.shield.min")));
                    dh_core::ui::check(ui, &mut c.shield_beep, t.t("ull.page.shield.beep"));
                });
            }
        });
        dh_core::ui::fold(t.tx("Memória", "Memory")).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::Slider::new(&mut c.clean_minutes, 0..=240).text(t.tx("minutos entre limpezas (0 desliga)", "minutes between clean-ups (0 is off)")));
                dh_core::ui::check(ui, &mut c.clean_in_game, t.t("ull.page.smartClean.duringGame"));
            });
            ui::help(ui, t.tx("De tempos em tempos, pede de volta a memória parada de programas grandes que não estão em primeiro plano. O Windows já faz isso quando falta memória; pode causar um engasgo quando esses programas voltam.", "Every so often, takes back idle memory of large programs that are not in front. Windows already does it when memory runs short; those programs may stutter when they return."));
            ui.horizontal_wrapped(|ui| {
                if ui::button(ui, t.tx("Limpar memória e DNS agora", "Clear memory and DNS now"), !s.busy).clicked() {
                    *order = Some(Order::Boost);
                }
                if let Some((dns, n)) = s.boost {
                    let d = if dns { t.t("optimizer.audit.dns.flushed") } else { t.tx("O cache de DNS não foi limpo", "The DNS cache was not cleared") };
                    let m = n.map_or(t.tx("memória não tocada durante o jogo", "memory left alone while playing").into(), |n| format!("{n} {}", t.tx("programas aliviados", "programs trimmed")));
                    ui.label(RichText::new(format!("{d}; {m}")).color(if dns { P.ok } else { P.warn }));
                }
            });
        });
        // dragging a slider would write the file on every step
        if done && !ctx.input(|i| i.pointer.any_down()) && !self.save.running() && *c != *lock(&guard().config) {
            let c = c.clone();
            self.save.start(&ctx, move || guard().set(c));
        }
        if *c != before {
            ctx.request_repaint();
        }
    }
}

impl Page for LatencyPage {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let g = guard();
        if self.c.is_none() {
            self.c = Some(lock(&g.config).clone());
        }
        g.watched.store(true, Ordering::Relaxed);
        let _ = widget::SENSORS.set(cx.sensors.shared.clone()); // the same one every time
        if let Some(r) = self.save.poll() {
            self.error = match r {
                Ok(Ok(())) => String::new(),
                Ok(Err(e)) => format!("{} {e}", t.t("ull.page.err.saveConfig")),
                Err(()) => t.t("ull.page.err.saveConfig").into(),
            };
        }
        let s = lock(&g.state).clone();
        let sensors = cx.sensors.snapshot();
        ui::title(ui, "Ultra Low Latency", t.tx("Prepara o Windows para o jogo e devolve tudo ao desligar, ao fechar o DarkHub ou na próxima abertura se algo falhar.", "Gets Windows ready for the game and gives everything back when turned off, when DarkHub closes, or the next time it opens if something fails."));
        let chosen = self.c.as_ref().is_some_and(|c| c.chosen().iter().any(|id| TWEAKS.iter().any(|x| x.0 == id && x.3)));
        if chosen || s.pending.iter().any(|p| p.1 == "administrator") {
            ui::admin_gate(ui, t, "ultra-latency");
        }
        if !self.error.is_empty() {
            ui::notice(ui, P.bad, &self.error);
        }
        ui::card(ui, |ui| ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 36.0;
            let pct = |v: Option<f32>| v.map_or("--".into(), |v| format!("{v:.0}%"));
            let peak = s.alert.is_some_and(|a| a.elapsed().as_secs() < 8);
            ui::stat(ui, "Ping", &s.ping.map_or("--".into(), |p| format!("{p} ms")), if peak { P.bad } else { P.strong });
            ui::stat(ui, "CPU", &pct(sensors.cpu_load), P.strong);
            ui::stat(ui, "RAM", &pct(sensors.ram_pct()), P.strong);
            ui::stat(ui, "GPU", &pct(sensors.main_gpu().and_then(|g| g.load)), P.strong);
            ui::stat(ui, t.tx("Relógio do Windows", "Windows timer"), &s.timer.map_or("--".into(), |v| format!("{} ms", t.num(v, 2))), P.strong);
        }));
        let mut order = None;
        self.view(ui, t, &s, &mut order);
        if let Some(o) = order {
            // the order must use the choice on the screen, not the last one saved
            if let Some(c) = self.c.clone() {
                self.save.start(ui.ctx(), move || {
                    let r = g.set(c);
                    g.order(o);
                    r
                });
            }
        }
        // live numbers
        ui.ctx().request_repaint_after(Duration::from_millis(if s.busy { 150 } else { 1000 }));
    }

    fn start(&mut self, _: &egui::Context) {
        self.started = true;
        guard().order(Order::Recover);
        widget::start();
    }

    fn hidden(&mut self, _: &mut Cx) {
        guard().watched.store(false, Ordering::Relaxed);
    }
}

impl Drop for LatencyPage {
    fn drop(&mut self) {
        if self.started {
            let (tx, rx) = std::sync::mpsc::channel();
            guard().order(Order::Close(tx));
            // what does not fit in this time is given back by the next start
            let _ = rx.recv_timeout(Duration::from_secs(20));
        }
    }
}
