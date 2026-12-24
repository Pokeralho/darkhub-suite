//! Network screen.
use crate::net::{self, Adapter, Bloat, Hop, Port, Speed, State, Tweak};
use crate::{Say, lock, say};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, sys};
use eframe::egui::{self, Color32, RichText, Sense, Stroke, Ui, pos2, vec2};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Server ready to choose: name, host, by TCP 443 (does not answer ping), group.
const SERVERS: &[(&str, &str, bool, &str)] = &[
    ("Cloudflare", "1.1.1.1", false, "dns"),
    ("Google DNS", "8.8.8.8", false, "dns"),
    ("Quad9", "9.9.9.9", false, "dns"),
    ("Steam", "api.steampowered.com", true, "game"),
    ("Epic Games", "www.epicgames.com", true, "game"),
    ("Riot Games", "auth.riotgames.com", true, "game"),
    ("AWS São Paulo", "dynamodb.sa-east-1.amazonaws.com", true, "region"),
    ("AWS Virginia", "dynamodb.us-east-1.amazonaws.com", true, "region"),
    ("AWS Oregon", "dynamodb.us-west-2.amazonaws.com", true, "region"),
    ("AWS Frankfurt", "dynamodb.eu-central-1.amazonaws.com", true, "region"),
    ("AWS Tokyo", "dynamodb.ap-northeast-1.amazonaws.com", true, "region"),
];
const KEEP: usize = 300;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tab {
    Live,
    Route,
    Speed,
    Dns,
    Ports,
    Adapters,
    Tweaks,
}

#[derive(Default)]
struct Live {
    stop: AtomicBool,
    samples: Mutex<Vec<Option<f64>>>,
    end: Mutex<Option<Option<Say>>>,
}

type Done = Result<Say, Say>;

pub struct Tools {
    tab: Tab,
    host: String,
    tcp: bool,
    live: Option<Arc<Live>>,
    route_host: String,
    hops: Arc<Mutex<Vec<Hop>>>,
    trace: Job<Result<(), Say>>,
    traced: bool,
    mtu_job: Job<Result<(u16, u32), Say>>,
    mtu: Option<(u16, u32)>,
    speed: Arc<Mutex<Speed>>,
    speed_job: Job<Result<(), Say>>,
    bloat_job: Job<Result<Bloat, Say>>,
    bloat: Option<Bloat>,
    dns_job: Job<Vec<(usize, f64)>>,
    dns: Option<Vec<(usize, f64)>>,
    port_host: String,
    ports: String,
    scan: Job<Result<Vec<(u16, Port)>, Say>>,
    found: Vec<(u16, Port)>,
    adapters_job: Job<Result<Vec<Adapter>, Say>>,
    adapters: Option<Vec<Adapter>>,
    dns_now_job: Job<net::DnsNow>,
    dns_now: Option<net::DnsNow>,
    metered_job: Job<bool>,
    metered: Option<bool>,
    state_job: Job<Result<(State, Vec<String>), Say>>,
    state: Option<State>,
    /// Tweaks with something to give back.
    saved: Vec<String>,
    exe: String,
    /// The change being made, by its button.
    acting: &'static str,
    act: Job<Done>,
    msg: Option<Done>,
    ask_reset: bool,
    ask_renew: bool,
    cancel: Arc<AtomicBool>,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            tab: Tab::Live,
            host: "1.1.1.1".into(),
            tcp: false,
            live: None,
            route_host: "1.1.1.1".into(),
            hops: Arc::default(),
            trace: Job::default(),
            traced: false,
            mtu_job: Job::default(),
            mtu: None,
            speed: Arc::default(),
            speed_job: Job::default(),
            bloat_job: Job::default(),
            bloat: None,
            dns_job: Job::default(),
            dns: None,
            port_host: "127.0.0.1".into(),
            ports: "21, 22, 80, 443, 3306, 8080".into(),
            scan: Job::default(),
            found: vec![],
            adapters_job: Job::default(),
            adapters: None,
            dns_now_job: Job::default(),
            dns_now: None,
            metered_job: Job::default(),
            metered: None,
            state_job: Job::default(),
            state: None,
            saved: vec![],
            exe: String::new(),
            acting: "",
            act: Job::default(),
            msg: None,
            ask_reset: false,
            ask_renew: false,
            cancel: Arc::default(),
        }
    }
}

fn ms(t: &I18n, v: Option<f64>) -> String {
    v.map_or("--".into(), |v| format!("{} ms", t.num(v, if v < 100.0 { 1 } else { 0 })))
}

fn stats(ui: &mut Ui, items: &[(&str, String, Color32)]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 28.0;
        for (l, v, c) in items {
            ui::stat(ui, l, v, *c);
        }
    });
}

fn chart(ui: &mut Ui, samples: &[Option<f64>], label: &str) {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 200.0), Sense::hover());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, label));
    let p = ui.painter_at(rect);
    let top = (samples.iter().flatten().copied().fold(0.0, f64::max) * 1.2 / 10.0).ceil().max(2.0) * 10.0;
    let plot = egui::Rect::from_min_max(rect.min + vec2(48.0, 6.0), rect.max - vec2(0.0, 14.0));
    for f in [0.0, 0.5, 1.0] {
        let y = plot.bottom() - plot.height() * f;
        p.hline(plot.x_range(), y, Stroke::new(1.0, P.line));
        p.text(pos2(plot.left() - 8.0, y), egui::Align2::RIGHT_CENTER, format!("{:.0}", top * f64::from(f)), theme::mono(11.0), P.muted);
    }
    let step = plot.width() / (samples.len().max(60) - 1) as f32;
    let at = |i: usize, v: f64| pos2(plot.left() + step * i as f32, plot.bottom() - (v / top) as f32 * plot.height());
    let mut line = vec![];
    for (i, s) in samples.iter().enumerate() {
        match s {
            Some(v) => line.push(at(i, *v)),
            None => {
                p.add(egui::Shape::line(std::mem::take(&mut line), Stroke::new(1.6, P.corona)));
                p.vline(plot.left() + step * i as f32, plot.bottom() + 3.0..=plot.bottom() + 12.0, Stroke::new(2.0, P.bad));
            }
        }
    }
    if let [one] = line[..] {
        p.circle_filled(one, 2.0, P.corona);
    }
    p.add(egui::Shape::line(line, Stroke::new(1.6, P.corona)));
}

fn field(ui: &mut Ui, label: &str, text: &mut String, width: f32, on: bool) -> bool {
    let l = ui.label(RichText::new(label).color(P.muted));
    let r = ui.add_enabled(on, egui::TextEdit::singleline(text).font(theme::mono(12.5)).desired_width(width).margin(7)).labelled_by(l.id);
    r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
}

/// Result of a job into its place, error into the message.
fn take<T: Send + 'static>(job: &mut Job<Result<T, Say>>, msg: &mut Option<Done>) -> Option<T> {
    match job.poll()? {
        Ok(Ok(v)) => return Some(v),
        Ok(Err(e)) => *msg = Some(Err(e)),
        Err(()) => *msg = Some(Err(say!("A operação parou por um erro interno.", "The operation stopped on an internal error."))),
    }
    None
}

impl Tools {
    fn run(&mut self, ctx: &egui::Context, name: &'static str, f: impl FnOnce() -> Done + Send + 'static) {
        self.msg = None;
        self.acting = name;
        self.act.start(ctx, f);
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if take(&mut self.trace, &mut self.msg).is_some() {}
        if let Some(v) = take(&mut self.mtu_job, &mut self.msg) {
            self.mtu = Some(v);
        }
        if take(&mut self.speed_job, &mut self.msg).is_some() {}
        if let Some(v) = take(&mut self.bloat_job, &mut self.msg) {
            self.bloat = Some(v);
        }
        if let Some(Ok(v)) = self.dns_job.poll() {
            if v.is_empty() {
                self.msg = Some(Err(say!("Nenhum servidor DNS respondeu. A porta 53 pode estar bloqueada nesta rede.", "No DNS server answered. Port 53 may be blocked on this network.")));
            }
            self.dns = Some(v);
        }
        if let Some(v) = take(&mut self.scan, &mut self.msg) {
            self.found = v;
        }
        if let Some(v) = take(&mut self.adapters_job, &mut self.msg) {
            self.adapters = Some(v);
        }
        if let Some(v) = self.dns_now_job.poll() {
            self.dns_now = Some(v.unwrap_or_default());
        }
        if let Some(v) = self.metered_job.poll() {
            self.metered = Some(v.unwrap_or(false));
        }
        if let Some((v, saved)) = take(&mut self.state_job, &mut self.msg) {
            (self.state, self.saved) = (Some(v), saved);
        }
        if let Some(r) = self.act.poll() {
            self.msg = Some(r.unwrap_or_else(|()| Err(say!("A operação parou por um erro interno.", "The operation stopped on an internal error."))));
            self.acting = "";
            self.adapters_job.start(ctx, net::adapters);
            self.dns_now_job.start(ctx, net::dns_now);
            if self.state.is_some() {
                self.read_state(ctx);
            }
        }
    }

    fn read_state(&mut self, ctx: &egui::Context) {
        self.state_job.start(ctx, || Ok((net::state()?, net::saved())));
    }

    fn live(&mut self, ui: &mut Ui, t: &I18n) {
        let running = self.live.as_ref().is_some_and(|l| lock(&l.end).is_none());
        let mut go = false;
        ui.horizontal_wrapped(|ui| {
            let now = SERVERS.iter().find(|s| s.1 == self.host && s.2 == self.tcp).map_or(t.t("netx.presetCustom"), |s| s.0);
            ui.add_enabled_ui(!running, |ui| {
                let r = dh_core::ui::combo("server").selected_text(now).width(170.0).height(400.0).show_ui(ui, |ui| {
                    for (g, key) in [("dns", "netx.group.dns"), ("game", "netx.group.game"), ("region", "netx.group.region")] {
                        ui::help(ui, t.t(key));
                        for s in SERVERS.iter().filter(|s| s.3 == g) {
                            if dh_core::ui::pick(ui, s.1 == self.host, s.0).clicked() {
                                (self.host, self.tcp) = (s.1.into(), s.2);
                            }
                        }
                    }
                });
                crate::named(&r.response, t.tx("Servidor pronto", "Preset server"));
            });
            go = field(ui, t.t("net.hostIp"), &mut self.host, 230.0, !running) && !running;
            ui.add_enabled_ui(!running, |ui| {
                let r = dh_core::ui::combo("mode").selected_text(if self.tcp { "TCP 443" } else { "ICMP" }).width(80.0).show_ui(ui, |ui| {
                    dh_core::ui::choice(ui, &mut self.tcp, false, t.t("netx.mode.icmp"));
                    dh_core::ui::choice(ui, &mut self.tcp, true, t.t("netx.mode.tcp"));
                });
                crate::named(&r.response, t.tx("Modo do teste", "Test mode"));
            });
            if running {
                if ui::button(ui, t.t("netx.stop"), true).clicked() {
                    if let Some(l) = &self.live {
                        l.stop.store(true, Relaxed);
                    }
                }
            } else {
                go |= ui::primary(ui, t.t("netx.startLive"), !self.host.trim().is_empty()).clicked();
            }
        });
        if go {
            let l = Arc::new(Live::default());
            self.live = Some(l.clone());
            let (host, tcp, ctx) = (self.host.clone(), self.tcp, ui.ctx().clone());
            std::thread::spawn(move || {
                let r = (|| -> Result<(), Say> {
                    let ip = net::resolve(&host)?;
                    while !l.stop.load(Relaxed) {
                        let at = Instant::now();
                        let v = net::probe(ip, tcp)?;
                        let mut s = lock(&l.samples);
                        s.push(v);
                        if s.len() > KEEP {
                            s.remove(0);
                        }
                        drop(s);
                        ctx.request_repaint();
                        std::thread::sleep(Duration::from_secs(1).saturating_sub(at.elapsed()));
                    }
                    Ok(())
                })();
                *lock(&l.end) = Some(r.err());
                ctx.request_repaint();
            });
        }
        let samples = self.live.as_ref().map(|l| lock(&l.samples).clone()).unwrap_or_default();
        if let Some(Some(Some(e))) = self.live.as_ref().map(|l| lock(&l.end).clone()) {
            ui::notice(ui, P.bad, e.of(t));
        }
        let s = net::stats(&samples);
        ui::card(ui, |ui| {
            let warn = |b| if b { P.warn } else { P.strong };
            stats(ui, &[
                (t.t("netx.now"), ms(t, samples.last().copied().flatten()), P.strong),
                (t.t("netx.min"), ms(t, s.min), P.strong),
                (t.t("netx.avg"), ms(t, s.avg), P.strong),
                (t.t("netx.max"), ms(t, s.max), P.strong),
                ("p95", ms(t, s.p95), P.strong),
                (t.t("netx.jitter"), ms(t, s.jitter), warn(s.jitter.is_some_and(|j| j > 5.0))),
                (t.t("netx.loss"), if samples.is_empty() { "--".into() } else { format!("{}%", t.num(s.loss, 1)) }, if s.loss > 2.0 { P.bad } else { warn(s.loss > 0.0) }),
            ]);
            ui.add_space(8.0);
            if samples.is_empty() {
                ui::help(ui, t.t("netx.liveEmpty"));
            } else {
                chart(ui, &samples, t.t("netx.chart"));
                ui::help(ui, &format!("{}: {} / {KEEP}", t.t("netx.samples"), samples.len()));
            }
        });
        ui::help(ui, t.t("netx.liveHelp"));
    }

    fn route(&mut self, ui: &mut Ui, t: &I18n) {
        let busy = self.trace.running() || self.mtu_job.running();
        ui.horizontal_wrapped(|ui| {
            let enter = field(ui, t.t("net.hostIp"), &mut self.route_host, 230.0, !busy);
            if self.trace.running() {
                if ui::button(ui, t.t("netx.stop"), true).clicked() {
                    self.cancel.store(true, Relaxed);
                }
                dh_core::ui::spinner(ui);
            } else if ui::primary(ui, t.t("netx.trace"), !busy).clicked() || (enter && !busy) {
                (self.msg, self.traced, self.cancel, self.hops) = (None, true, Arc::default(), Arc::default());
                let (h, c, out, ctx) = (self.route_host.clone(), self.cancel.clone(), self.hops.clone(), ui.ctx().clone());
                self.trace.start(ui.ctx(), move || {
                    net::trace(net::resolve(&h)?, 30, &c, |hop| {
                        lock(&out).push(hop);
                        ctx.request_repaint();
                    })
                });
            }
            if ui::button(ui, t.t(if self.mtu_job.running() { "net.running" } else { "netx.mtuRun" }), !busy).on_hover_text(t.t("netx.mtuHelp")).clicked() {
                (self.msg, self.mtu) = (None, None);
                let h = self.route_host.clone();
                self.mtu_job.start(ui.ctx(), move || net::mtu(&h));
            }
        });
        if let Some((m, n)) = self.mtu {
            ui::card(ui, |ui| {
                ui::stat(ui, "MTU", &format!("{m} bytes"), P.strong);
                ui::help(ui, &format!("{} ({n} {})", t.t(if m == 1500 { "netx.mtuOk" } else { "netx.mtuLow" }), t.t("netx.probes")));
            });
        }
        let hops = lock(&self.hops).clone();
        ui::card(ui, |ui| {
            ui::section(ui, t.t("netx.hops"));
            if !self.traced {
                ui::help(ui, t.t("netx.traceEmpty"));
                return;
            }
            let best = |h: &Hop| h.ms.iter().flatten().copied().reduce(f64::min);
            let top = hops.iter().filter_map(best).fold(1.0, f64::max);
            egui::Grid::new("hops").num_columns(4).spacing([24.0, 6.0]).show(ui, |ui| {
                for h in ["#", "IP", "RTT (3x)", t.t("netx.best")] {
                    ui::help(ui, h);
                }
                ui.end_row();
                for h in &hops {
                    ui.label(RichText::new(h.n.to_string()).font(theme::mono(12.5)).color(P.muted));
                    match h.ip {
                        Some(ip) => ui.label(RichText::new(ip.to_string()).font(theme::mono(12.5)).color(if h.last { P.strong } else { P.text })),
                        None => ui.label(RichText::new(t.t("netx.noReply")).color(P.muted)),
                    };
                    ui.label(RichText::new(h.ms.map(|m| m.map_or("*".into(), |v| t.num(v, 1))).join("  ")).font(theme::mono(12.5)).color(P.soft));
                    ui.horizontal(|ui| {
                        if let Some(b) = best(h) {
                            ui::bar(ui, (b / top) as f32, P.corona, 160.0);
                        }
                        ui.label(RichText::new(ms(t, best(h))).font(theme::mono(12.5)));
                    });
                    ui.end_row();
                }
            });
            if !self.trace.running() && !hops.is_empty() && !hops.last().is_some_and(|h| h.last) {
                ui::help(ui, t.tx("O destino não respondeu ao ping; o caminho até ele pode continuar.", "The destination did not answer the ping; the path may go on."));
            }
        });
    }

    fn speed(&mut self, ui: &mut Ui, t: &I18n) {
        let busy = self.speed_job.running() || self.bloat_job.running();
        if self.metered.is_none() && !self.metered_job.running() {
            self.metered_job.start(ui.ctx(), net::metered);
        }
        ui::notice(ui, if self.metered == Some(true) { P.bad } else { P.warn }, &format!("{}{}", if self.metered == Some(true) { t.tx("O Windows marca esta conexão como limitada: o teste pode consumir a sua franquia ou gerar cobrança. ", "Windows marks this connection as metered: the test may use up your data plan or be charged. ") } else { "" }, t.tx("Cada teste desta aba gasta cerca de 250 MB a cada 100 Mbps da conexão (em 500 Mbps, mais de 1 GB).", "Each test on this tab uses about 250 MB for every 100 Mbps of the connection (at 500 Mbps, over 1 GB).")));
        ui::card(ui, |ui| {
            let s = lock(&self.speed).clone();
            let mb = |v: Option<f64>| v.map_or("--".into(), |v| format!("{} Mbps", t.num(v, if v < 100.0 { 1 } else { 0 })));
            let live = |n| if self.speed_job.running() && s.phase == n { P.muted } else { P.strong };
            stats(ui, &[("Ping", ms(t, s.ping), live(0)), ("Download", mb(s.down), live(1)), ("Upload", mb(s.up), live(2))]);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if self.speed_job.running() {
                    if ui::button(ui, t.t("netx.stop"), true).clicked() {
                        self.cancel.store(true, Relaxed);
                    }
                    dh_core::ui::spinner(ui);
                    ui.ctx().request_repaint_after(Duration::from_millis(200));
                } else if ui::primary(ui, t.tx("Testar velocidade", "Test speed"), !busy).clicked() {
                    (self.msg, self.cancel) = (None, Arc::default());
                    *lock(&self.speed) = Speed::default();
                    let (s, c) = (self.speed.clone(), self.cancel.clone());
                    self.speed_job.start(ui.ctx(), move || net::speed(&s, &c));
                }
                ui::help(ui, t.tx("Usa speed.cloudflare.com por cerca de 20 s, na velocidade máxima da conexão.", "Uses speed.cloudflare.com for about 20 s, at the full speed of the connection."));
            });
        });
        ui::card(ui, |ui| {
            ui::section(ui, t.t("netx.tab.bloat"));
            ui::help(ui, t.t("netx.bloatHelp"));
            ui.horizontal(|ui| {
                field(ui, t.t("netx.pingTarget"), &mut self.host, 200.0, !busy);
                if ui::button(ui, t.t(if self.bloat_job.running() { "netx.bloatRunning" } else { "netx.bloatRun" }), !busy).clicked() {
                    (self.msg, self.bloat, self.cancel) = (None, None, Arc::default());
                    let (h, c) = (self.host.clone(), self.cancel.clone());
                    self.bloat_job.start(ui.ctx(), move || net::bloat(&h, &c));
                }
                if self.bloat_job.running() {
                    if ui::button(ui, t.t("netx.cancel"), true).clicked() {
                        self.cancel.store(true, Relaxed);
                    }
                    dh_core::ui::spinner(ui);
                }
            });
            if let Some(b) = &self.bloat {
                let g = net::grade(b.added, b.lost);
                let c = if g.starts_with('A') { P.ok } else if g == "B" { P.warn } else { P.bad };
                ui.add_space(6.0);
                stats(ui, &[
                    (t.t("netx.grade"), g.into(), c),
                    (t.t("netx.idle"), ms(t, b.idle.median), P.strong),
                    (t.tx("Ping baixando", "Ping downloading"), format!("{} ({} Mbps)", ms(t, b.down.0.median), t.num(b.down.1, 0)), P.strong),
                    (t.tx("Ping enviando", "Ping uploading"), format!("{} ({} Mbps)", ms(t, b.up.0.median), t.num(b.up.1, 0)), P.strong),
                    (t.t("netx.added"), format!("+{}", ms(t, Some(b.added))), c),
                    (t.t("netx.jitterLoaded"), ms(t, b.down.0.jitter.into_iter().chain(b.up.0.jitter).reduce(f64::max)), P.strong),
                    (t.t("netx.loss"), format!("{}%", t.num(b.lost, 1)), if b.lost > 3.0 { P.bad } else { P.strong }),
                ]);
                ui.label(t.t(if g.starts_with('A') { "netx.bloatGood" } else { "netx.bloatBad" }));
            }
        });
    }

    fn dns(&mut self, ui: &mut Ui, t: &I18n) {
        let admin = ui::admin_gate(ui, t, "networktools");
        let busy = self.act.running() || self.dns_job.running();
        if let Some(now) = &self.dns_now {
            if let Some(s) = &now.state {
                let kind = t.t(if s.fixed { "netx.dnsStatic" } else { "netx.dnsAuto" });
                let all: Vec<&str> = s.servers.iter().chain(&s.six).map(String::as_str).collect();
                ui.label(RichText::new(format!("{} ({}): {}  ·  {kind}", t.t("netx.dnsCurrent"), s.adapter, if all.is_empty() { "--".into() } else { all.join(", ") })).color(P.soft));
            }
            if let Some(o) = &now.other {
                ui::notice(ui, P.warn, &t.tx("A internet está passando por {n}, que usa o próprio DNS. O que você escolher aqui vale para a placa de rede do PC e só tem efeito quando essa conexão for desligada.", "The internet is going through {n}, which uses its own DNS. What you choose here is for the PC's network card and only has effect once that connection is off.").replace("{n}", o));
            }
        }
        ui.horizontal_wrapped(|ui| {
            if ui::primary(ui, t.t(if self.dns_job.running() { "netx.dnsRunning" } else { "netx.dnsRun" }), !busy).clicked() {
                self.msg = None;
                self.dns_job.start(ui.ctx(), net::dns_compare);
            }
            if let Some(l) = self.dns_now.as_ref().map(|d| &d.undo).filter(|l| !l.is_empty()) {
                let what = l.iter().map(|s| if s.is_empty() { t.t("netx.dnsAuto") } else { s }).collect::<Vec<_>>().join("  ·  ");
                if ui::button(ui, &format!("{} ({what})", t.t("netx.dnsUndo")), admin && !busy).clicked() {
                    self.run(ui.ctx(), "dns", net::dns_restore);
                }
            }
            if busy {
                dh_core::ui::spinner(ui);
            }
        });
        ui::help(ui, t.t("netx.dnsHelp"));
        ui::help(ui, t.tx("Os dois endereços de cada servidor são testados. A escolha e o desfazer são os mesmos do Otimizador.", "Both addresses of each server are tested. The choice and its undo are the same as in the Optimizer."));
        let Some(rows) = self.dns.clone().filter(|r| !r.is_empty()) else { return };
        ui::card(ui, |ui| {
            egui::Grid::new("dns").num_columns(4).spacing([28.0, 6.0]).show(ui, |ui| {
                for (n, (i, v)) in rows.iter().enumerate() {
                    let d = &net::DNS[*i];
                    ui.label(RichText::new(d.name).color(if n == 0 { P.strong } else { P.text }));
                    ui.label(RichText::new(d.ip.join(" / ")).font(theme::mono(12.5)).color(P.soft));
                    ui.label(RichText::new(ms(t, Some(*v))).font(theme::mono(12.5)));
                    if ui::button(ui, t.t(if n == 0 { "netx.dnsApplyBest" } else { "netx.use" }), admin && !busy).clicked() {
                        self.run(ui.ctx(), "dns", move || net::dns_apply(d.ip));
                    }
                    ui.end_row();
                }
            });
            let off = net::DNS.len() - rows.len();
            if off > 0 {
                ui::help(ui, &format!("{off} {}", t.t("netx.dnsFailed")));
            }
        });
    }

    fn ports(&mut self, ui: &mut Ui, t: &I18n) {
        let busy = self.scan.running();
        ui.horizontal_wrapped(|ui| {
            let a = field(ui, t.t("net.hostIp"), &mut self.port_host, 200.0, !busy);
            let b = field(ui, t.t("net.portsLabel"), &mut self.ports, 300.0, !busy);
            if ui::primary(ui, t.t(if busy { "net.scanning" } else { "net.startScan" }), !busy).clicked() || ((a || b) && !busy) {
                self.msg = None;
                self.found.clear();
                match net::parse_ports(&self.ports) {
                    Err(e) => self.msg = Some(Err(e)),
                    Ok(p) => {
                        self.cancel = Arc::default();
                        let (h, c) = (self.port_host.clone(), self.cancel.clone());
                        self.scan.start(ui.ctx(), move || net::scan(&h, &p, &c));
                    }
                }
            }
            if busy {
                if ui::button(ui, t.t("netx.stop"), true).clicked() {
                    self.cancel.store(true, Relaxed);
                }
                dh_core::ui::spinner(ui);
            }
        });
        ui::help(ui, t.tx("Aceita faixas, como 8000-8010. Verifique só máquinas suas ou com permissão.", "Accepts ranges, such as 8000-8010. Only check machines that are yours or that you may test."));
        ui::help(ui, t.tx("Este teste vê as portas de dentro da sua rede. Ele não mostra se uma porta está aberta para a internet: isso depende do roteador e do provedor, e só um teste feito de fora responde.", "This test sees the ports from inside your network. It does not show whether a port is open to the internet: that depends on the router and the provider, and only a test made from outside can tell."));
        if self.found.is_empty() {
            return;
        }
        ui::card(ui, |ui| {
            let n = |k| self.found.iter().filter(|p| p.1 == k).count();
            ui.label(format!("{} {}, {} {}, {} {}", n(Port::Open), t.tx("abertas", "open"), n(Port::Closed), t.tx("fechadas", "closed"), n(Port::Silent), t.tx("sem resposta", "without an answer")));
            egui::Grid::new("ports").num_columns(2).spacing([40.0, 5.0]).show(ui, |ui| {
                let mut v: Vec<_> = self.found.iter().collect();
                v.sort_by_key(|p| p.1 != Port::Open);
                for (p, k) in v {
                    ui.label(RichText::new(p.to_string()).font(theme::mono(12.5)));
                    let (s, c) = match k {
                        Port::Open => (t.tx("Aberta", "Open"), P.ok),
                        Port::Closed => (t.tx("Fechada", "Closed"), P.muted),
                        Port::Silent => (t.tx("Sem resposta (filtrada)", "No answer (filtered)"), P.warn),
                    };
                    ui.label(RichText::new(s).color(c));
                    ui.end_row();
                }
            });
        });
    }

    fn adapters(&mut self, ui: &mut Ui, t: &I18n) {
        let busy = self.act.running();
        ui.horizontal_wrapped(|ui| {
            if ui::button(ui, t.t("netx.reload"), !self.adapters_job.running()).clicked() {
                self.adapters_job.start(ui.ctx(), net::adapters);
            }
            if ui::button(ui, t.t("net.cleanDns"), !busy).clicked() {
                self.run(ui.ctx(), "flush", net::flush_dns);
            }
            if ui::button(ui, t.t("net.renewIp"), !busy).clicked() {
                self.ask_renew = true;
            }
            if ui::button(ui, t.tx("Redefinir Winsock e TCP/IP...", "Reset Winsock and TCP/IP..."), !busy && sys::elevated()).on_disabled_hover_text(t.t("netx.admin")).clicked() {
                self.ask_reset = true;
            }
            if busy {
                dh_core::ui::spinner(ui);
            }
        });
        if self.ask_renew {
            if let Some(yes) = ui::confirm(ui.ctx(), t, "net-renew", t.tx("Renovar o endereço IP?", "Renew the IP address?"), t.tx("A internet cai por alguns segundos, ou por até quatro minutos se o roteador demorar. Chamadas e downloads em andamento param. Não feche o DarkHub no meio: o PC pode ficar sem endereço até você renovar de novo ou reiniciar.", "The internet drops for a few seconds, or up to four minutes if the router is slow. Calls and downloads in progress stop. Do not close DarkHub midway: the PC may be left without an address until you renew again or restart."), t.tx("Renovar", "Renew")) {
                self.ask_renew = false;
                if yes {
                    self.run(ui.ctx(), "renew", net::renew_ip);
                }
            }
        }
        if self.ask_reset {
            if let Some(yes) = ui::confirm(ui.ctx(), t, "net-reset", t.t("netx.resetTitle"), t.t("netx.resetBody"), t.t("netx.resetConfirm")) {
                self.ask_reset = false;
                if yes {
                    self.run(ui.ctx(), "reset", net::reset_stack);
                }
            }
        }
        let draw = |ui: &mut Ui, a: &Adapter| {
            ui::card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui::icon(ui, if a.wifi { "Wifi" } else { "Network" }, 16.0, if a.up { P.corona } else { P.muted });
                    ui::section(ui, &a.name);
                    ui::help(ui, &a.description);
                });
                let mut rows = vec![];
                let mut row = |k: &str, v: String| rows.push((k.to_string(), v));
                row(t.tx("Endereços", "Addresses"), a.ips.join("\n"));
                if a.up {
                    row(t.tx("Roteador", "Router"), a.gateways.join("\n"));
                    row("DNS", a.dns.join("\n"));
                    row("DHCP", t.t(if a.dhcp { "netx.on" } else { "netx.off" }).into());
                    row(t.tx("Velocidade do link", "Link speed"), if a.mbps > 0.0 { format!("{} Mbps", t.num(a.mbps, 0)) } else { String::new() });
                    row("MTU", if a.mtu > 0 { a.mtu.to_string() } else { String::new() });
                }
                row("MAC", a.mac.clone());
                if let Some(s) = &a.signal {
                    row(t.tx("Rede Wi-Fi", "Wi-Fi network"), if s.ssid.is_empty() { t.tx("O Windows só mostra o nome com a permissão de localização ligada", "Windows only shows the name with the location permission on").into() } else { s.ssid.clone() });
                    row(t.tx("Sinal", "Signal"), format!("{}%  ·  {}{}", s.percent, s.kind, s.channel.map(|c| format!("  ·  {} {c}", t.tx("canal", "channel"))).unwrap_or_default()));
                    row(t.tx("Taxa (recebe / envia)", "Rate (receive / send)"), format!("{} / {} Mbps", t.num(s.rx, 0), t.num(s.tx, 0)));
                }
                ui::facts(ui, &a.guid, &rows);
            });
        };
        let Some(v) = &self.adapters else {
            dh_core::ui::spinner(ui);
            return;
        };
        for a in v.iter().filter(|a| a.up) {
            draw(ui, a);
        }
        let off: Vec<_> = v.iter().filter(|a| !a.up).collect();
        if !off.is_empty() {
            dh_core::ui::fold(format!("{} ({})", t.tx("Desconectados", "Disconnected"), off.len())).show(ui, |ui| off.iter().for_each(|a| draw(ui, a)));
        }
    }

    fn tweaks(&mut self, ui: &mut Ui, t: &I18n) {
        let admin = ui::admin_gate(ui, t, "networktools");
        ui::help(ui, t.t("netx.tweaksHelp"));
        let Some(st) = self.state.clone() else {
            if self.state_job.running() {
                dh_core::ui::spinner(ui);
            } else if ui::button(ui, t.tx("Tentar de novo", "Try again"), true).clicked() {
                self.msg = None;
                self.read_state(ui.ctx());
            }
            return;
        };
        let on = admin && !self.act.running() && !self.state_job.running();
        let prop = |k: &str| st.adapters.iter().map(|a| format!("{}: {}", a.name, a.props.get(k).map_or(t.t("netx.na"), |p| if p.display.is_empty() { &p.value } else { &p.display }))).collect::<Vec<_>>().join("  ·  ");
        let power = st.adapters.iter().map(|a| format!("{}: {}", a.name, t.t(match a.power.as_str() { "Enabled" => "netx.on", "Disabled" => "netx.off", _ => "netx.na" }))).collect::<Vec<_>>().join("  ·  ");
        let ecn = net::show(&st.tcp, "ecn");
        let qos = st.qos.iter().map(|q| format!("{} (DSCP {})", net::show(q, "app"), net::show(q, "dscp"))).collect::<Vec<_>>().join("  ·  ");
        let mut go: Option<(Tweak, Option<String>)> = None;
        for (tw, title, now) in [(Tweak::Interrupts, "im", prop("*InterruptModeration")), (Tweak::Flow, "fc", prop("*FlowControl")), (Tweak::Power, "ps", power), (Tweak::Ecn, "ecn", ecn.clone()), (Tweak::Qos, "qos", if qos.is_empty() { t.t("netx.none").into() } else { qos })] {
            ui::card(ui, |ui| {
                ui::section(ui, t.t(&format!("netx.tw.{title}")));
                ui::help(ui, t.t(&format!("netx.tw.{title}Desc")));
                ui.label(RichText::new(format!("{}: {}", t.t("netx.currentValue"), if now.is_empty() { "--" } else { &now })).font(theme::mono(12.0)).color(P.soft));
                ui.horizontal(|ui| {
                    match tw {
                        Tweak::Ecn => {
                            for (v, k) in [("Enabled", "netx.enable"), ("Disabled", "netx.disable")] {
                                if ui::button(ui, t.t(k), on && !ecn.eq_ignore_ascii_case(v) && ecn != "--").clicked() {
                                    go = Some((tw, Some(v.into())));
                                }
                            }
                        }
                        Tweak::Qos => {
                            ui.add(egui::TextEdit::singleline(&mut self.exe).hint_text("cs2.exe").desired_width(150.0).margin(7)).widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t.t("netx.exe")));
                            if ui::button(ui, t.t("netx.create"), on && net::exe_ok(&self.exe)).clicked() {
                                go = Some((tw, Some(self.exe.trim().into())));
                            }
                        }
                        _ => {
                            if ui::button(ui, t.t("netx.apply"), on).clicked() {
                                go = Some((tw, Some(String::new())));
                            }
                        }
                    }
                    let saved = self.saved.iter().any(|s| s == tw.id());
                    if ui::button(ui, t.t("netx.restore"), on && saved).on_disabled_hover_text(t.t(if saved { "netx.admin" } else { "netx.nothingSaved" })).clicked() {
                        go = Some((tw, None));
                    }
                    if self.acting == tw.id() {
                        dh_core::ui::spinner(ui);
                    }
                });
            });
        }
        if let Some((tw, v)) = go {
            self.run(ui.ctx(), tw.id(), move || v.map_or_else(|| net::untweak(tw), |v| net::tweak(tw, &v)));
        }
        dh_core::ui::fold(t.t("netx.stateTitle")).show(ui, |ui| {
            let mut rows = vec![];
            for a in &st.adapters {
                let nagle = t.t(if a.ack.as_u64() == Some(1) && a.nodelay.as_u64() == Some(1) { "netx.off" } else { "netx.default" });
                rows.push((format!("{} ({})", a.name, a.description), format!("{}  ·  MTU {}  ·  EEE {}  ·  Nagle {nagle}", a.speed, a.mtu, a.props.get("*EEE").map_or(t.t("netx.na"), |p| &p.display))));
            }
            rows.push(("TCP".into(), format!("ECN {ecn}  ·  Autotuning {}  ·  Timestamps {}", net::show(&st.tcp, "autotuning"), net::show(&st.tcp, "timestamps"))));
            rows.push(("Offload".into(), format!("RSS {}  ·  RSC {}", net::show(&st.offload, "rss"), net::show(&st.offload, "rsc"))));
            rows.push(("MMCSS".into(), format!("NetworkThrottlingIndex {}  ·  SystemResponsiveness {}", net::show(&st.mmcss, "throttling"), net::show(&st.mmcss, "responsiveness"))));
            ui::facts(ui, "net-state", &rows);
            if ui::button(ui, t.t("netx.reload"), !self.state_job.running()).clicked() {
                self.read_state(ui.ctx());
            }
        });
        ui::help(ui, t.t("netx.elsewhere"));
    }
}

impl dh_core::Page for Tools {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        self.poll(ui.ctx());
        ui::title(ui, t.t("net.toolkit"), t.tx("Latência, rota, velocidade, DNS, portas e adaptadores.", "Latency, route, speed, DNS, ports and adapters."));
        let before = self.tab;
        ui::tabs(ui, &mut self.tab, &[
            (Tab::Live, t.t("net.tab.ping")),
            (Tab::Route, t.t("netx.tab.route")),
            (Tab::Speed, t.tx("Velocidade", "Speed")),
            (Tab::Dns, "DNS"),
            (Tab::Ports, t.tx("Portas", "Ports")),
            (Tab::Adapters, t.tx("Adaptadores e reparos", "Adapters and repairs")),
            (Tab::Tweaks, t.t("netx.tab.tweaks")),
        ]);
        if self.tab != before && !self.act.running() {
            self.msg = None;
        }
        if self.tab == Tab::Dns && self.dns_now.is_none() && !self.dns_now_job.running() {
            self.dns_now_job.start(ui.ctx(), net::dns_now);
        }
        if self.tab == Tab::Adapters && self.adapters.is_none() && !self.adapters_job.running() && self.msg.is_none() {
            self.adapters_job.start(ui.ctx(), net::adapters);
        }
        if self.tab == Tab::Tweaks && self.state.is_none() && !self.state_job.running() && self.msg.is_none() {
            self.read_state(ui.ctx());
        }
        if let Some(m) = &self.msg {
            let (c, s) = match m {
                Ok(s) => (P.ok, s),
                Err(s) => (P.bad, s),
            };
            ui::notice(ui, c, s.of(t));
        }
        match self.tab {
            Tab::Live => self.live(ui, t),
            Tab::Route => self.route(ui, t),
            Tab::Speed => self.speed(ui, t),
            Tab::Dns => self.dns(ui, t),
            Tab::Ports => self.ports(ui, t),
            Tab::Adapters => self.adapters(ui, t),
            Tab::Tweaks => self.tweaks(ui, t),
        }
    }
    fn open_tab(&mut self, tab: &str) {
        self.tab = match tab {
            "route" => Tab::Route,
            "speed" | "bloat" => Tab::Speed,
            "dns" => Tab::Dns,
            "ports" => Tab::Ports,
            "adapters" | "diag" => Tab::Adapters,
            "tweaks" => Tab::Tweaks,
            _ => Tab::Live,
        };
    }
}
