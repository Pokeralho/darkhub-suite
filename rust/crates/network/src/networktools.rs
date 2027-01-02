//! Network screen: the connection at a glance, the way to a server, speed, DNS, ports, adapters and the tweaks of latency.
use crate::drops::Drops;
use crate::net::{self, Adapter, Bloat, Health, Hop, Port, Ran, Speed, State, Stats, Tweak};
use crate::{Say, say};
use dh_core::chart::{self, Line, Look};
use dh_core::history::Metric;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P, part};
use dh_core::ui::{self, Job};
use dh_core::work::{Out, Stream};
use dh_core::{Cx, motion};
use eframe::egui::{self, Color32, FontId, Rect, Response, RichText, Role, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Server ready to choose: name, host, by TCP 443 (does not answer ping), icon and name of its group.
const SERVERS: [(&str, &str, bool, &str, &str); 11] = [
    ("Cloudflare", "1.1.1.1", false, "Globe", "netx.group.dns"),
    ("Google DNS", "8.8.8.8", false, "Globe", "netx.group.dns"),
    ("Quad9", "9.9.9.9", false, "Globe", "netx.group.dns"),
    ("Steam", "api.steampowered.com", true, "Gamepad2", "netx.group.game"),
    ("Epic Games", "www.epicgames.com", true, "Gamepad2", "netx.group.game"),
    ("Riot Games", "auth.riotgames.com", true, "Gamepad2", "netx.group.game"),
    ("AWS São Paulo", "dynamodb.sa-east-1.amazonaws.com", true, "Server", "netx.group.region"),
    ("AWS Virginia", "dynamodb.us-east-1.amazonaws.com", true, "Server", "netx.group.region"),
    ("AWS Oregon", "dynamodb.us-west-2.amazonaws.com", true, "Server", "netx.group.region"),
    ("AWS Frankfurt", "dynamodb.eu-central-1.amazonaws.com", true, "Server", "netx.group.region"),
    ("AWS Tokyo", "dynamodb.ap-northeast-1.amazonaws.com", true, "Server", "netx.group.region"),
];
/// Ten minutes, one a second.
const KEEP: usize = 600;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tab {
    Live,
    Drops,
    Route,
    Speed,
    Dns,
    Ports,
    Adapters,
    Tweaks,
}
#[derive(Clone, Copy, PartialEq)]
enum Ask {
    Renew,
    Reset,
    Forget,
    ForgetDrops,
}
type Done = Result<Say, Say>;

// ---------------------------------------------------------------- pieces

fn ms(t: &I18n, v: f64) -> String {
    format!("{} ms", t.num(v, usize::from(v < 9.95)))
}
fn mbps(t: &I18n, v: f64) -> String {
    if v < 1000.0 { format!("{} Mbps", t.num(v, usize::from(v < 9.95))) } else { format!("{} Gbps", t.num(v / 1000.0, usize::from(v % 1000.0 != 0.0))) }
}
fn word(t: &I18n, rank: usize) -> &'static str {
    [("ótimo", "great"), ("bom", "good"), ("regular", "fair"), ("ruim", "bad")].map(|(pt, en)| t.tx(pt, en))[rank.min(3)]
}
fn tint(rank: usize) -> Color32 {
    [P.ok, P.ok, P.warn, P.bad][rank.min(3)]
}
fn internal() -> Say {
    say!("A operação parou por um erro interno.", "The operation stopped on an internal error.")
}
/// How long something takes, in the two largest units.
pub(crate) fn lasts(t: &I18n, secs: f64) -> String {
    let s = secs.round().max(1.0) as u64;
    match s {
        ..60 => format!("{s} s"),
        60..3600 => format!("{} min", (s + 30) / 60),
        _ if s % 3600 < 60 => format!("{} h", t.num((s / 3600) as f64, 0)),
        _ => format!("{} h {} min", t.num((s / 3600) as f64, 0), s % 3600 / 60),
    }
}

/// Two columns, the first about twice as wide; one under the other when the window is narrow.
fn split(ui: &mut Ui, left: impl FnOnce(&mut Ui), right: impl FnOnce(&mut Ui)) {
    const GAP: f32 = 10.0;
    let all = ui.available_width();
    if all < 820.0 {
        left(ui);
        return right(ui);
    }
    let second = ((all - GAP) * 0.34).round();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        for (wide, add) in [(all - GAP - second, Box::new(left) as Box<dyn FnOnce(&mut Ui)>), (second, Box::new(right))] {
            ui.vertical(|ui| {
                ui.set_width(wide);
                add(ui);
            });
        }
    });
}

/// A labelled field; true when Enter was pressed in it.
fn field(ui: &mut Ui, label: &str, text: &mut String, width: f32, on: bool) -> bool {
    let l = ui.label(RichText::new(label).color(P.muted));
    let r = ui.add_enabled(on, egui::TextEdit::singleline(text).font(theme::mono(12.5)).desired_width(width).margin(7)).labelled_by(l.id);
    r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
}

/// The title of a part, with what can be done to it at the right.
fn heading(ui: &mut Ui, text: &str, tip: &str, actions: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui::at_right(ui, actions);
        ui::section(ui, text);
        if !tip.is_empty() {
            ui::tip(ui, tip);
        }
    });
}

/// What belongs to a colour, and how much it is now.
fn legend(ui: &mut Ui, color: Color32, name: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 7.0;
        let (r, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 4.0, color);
        ui.label(RichText::new(name).size(12.5).color(P.soft));
        ui.label(RichText::new(value).font(theme::mono(12.5)).color(P.strong));
    });
}

/// A place on the way to the internet.
struct Stop<'a> {
    icon: &'static str,
    tint: Color32,
    name: &'a str,
    line: &'a str,
}
/// The way between two places: the time to the farther one, what it is made of, and whether nothing comes back.
struct Leg {
    took: String,
    about: String,
    tint: Color32,
    cut: bool,
}
/// This PC, the router and the server, with what it takes to reach each one. `fresh`: seconds since the last answer, which
/// runs along the way as a light.
fn way(ui: &mut Ui, stops: &[Stop; 3], legs: &[Leg; 2], fresh: f32) {
    const SIDE: f32 = 58.0;
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), SIDE + 46.0), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Image, true, stops.iter().map(|s| format!("{} {}", s.name, s.line)).chain(legs.iter().map(|l| format!("{} {}", l.took, l.about))).collect::<Vec<_>>().join(", ")));
    if !ui.is_rect_visible(r) {
        return;
    }
    let edge = (r.width() / 6.0).min(92.0);
    let (x, y) = ([r.left() + edge, r.center().x, r.right() - edge], r.top() + SIDE / 2.0);
    let p = ui.painter();
    let ends = |n: usize| (x[n] + SIDE / 2.0 + 8.0, x[n + 1] - SIDE / 2.0 - 8.0);
    for (n, l) in legs.iter().enumerate() {
        let (a, b) = ends(n);
        if l.cut {
            p.extend(Shape::dashed_line(&[pos2(a, y), pos2(b, y)], Stroke::new(2.0, P.bad), 5.0, 6.0));
        } else {
            p.hline(a..=b, y, Stroke::new(2.0, l.tint.gamma_multiply(0.55)));
        }
    }
    const RUN: f32 = 0.7;
    if fresh < RUN && !legs[1].cut && motion::flows(ui.ctx()) {
        let head = egui::lerp(x[0]..=x[2], motion::out(fresh / RUN));
        for n in 0..14 {
            let at = head - n as f32 * 5.0;
            if let Some(l) = (0..2).find(|l| (ends(*l).0..=ends(*l).1).contains(&at)) {
                p.circle_filled(pos2(at, y), 3.2 - n as f32 * 0.16, legs[l].tint.gamma_multiply(1.0 - n as f32 / 14.0));
            }
        }
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }
    for (n, l) in legs.iter().enumerate().filter(|l| !l.1.took.is_empty()) {
        let (a, b) = ends(n);
        let color = if l.cut { P.bad } else { P.strong };
        let g = ui::text_in(ui, &l.took, theme::mono(13.0), color, b - a - 26.0, 1);
        let at = Rect::from_center_size(pos2((a + b) / 2.0, y), g.size() + vec2(22.0, 9.0));
        p.rect(at, 12.0, P.raised, Stroke::new(1.0, if l.cut { P.bad.gamma_multiply(0.6) } else { P.line_strong }), StrokeKind::Inside);
        p.galley(at.center() - g.size() / 2.0, g, color);
        let g = ui::text_in(ui, &l.about, FontId::proportional(12.0), P.muted, b - a, 1);
        p.galley(pos2((a + b - g.size().x) / 2.0, y + 20.0), g, P.muted);
    }
    for (s, x) in stops.iter().zip(x) {
        ui::glyph_at(ui, s.icon, s.tint, Rect::from_center_size(pos2(x, y), Vec2::splat(SIDE)), 0.0);
        let mut y = r.top() + SIDE + 7.0;
        for (text, font, color) in [(s.name, theme::medium(13.0), P.strong), (s.line, theme::mono(11.5), P.muted)] {
            let g = ui::text_in(ui, text, font, color, edge * 2.0 + 60.0, 1);
            let tall = g.size().y;
            p.galley(pos2((x - g.size().x / 2.0).clamp(r.left(), (r.right() - g.size().x).max(r.left())), y), g, color);
            y += tall + 1.0;
        }
    }
}

/// A server and the time to it, which the chart follows when it is chosen. `time`: still being measured without one.
fn spot(ui: &mut Ui, icon: &'static str, name: &str, on: bool, time: Option<(&str, Option<f64>)>) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::click());
    let enabled = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::selected(Role::Button, enabled, on, format!("{name} {}", time.map_or("", |t| t.0))));
    if !ui.is_rect_visible(r) {
        return resp;
    }
    let hot = ui::surface(ui, r, &resp, part::net(), on);
    let lit = hot.max(f32::from(u8::from(on)));
    ui::icon_lit(ui, icon, pos2(r.left() + 23.0, r.center().y), 17.0, P.soft.lerp_to_gamma(part::net(), lit), lit);
    let mut right = r.right() - 14.0;
    match time {
        None => {
            right -= 44.0;
            let at = Rect::from_center_size(pos2(right + 22.0, r.center().y), vec2(44.0, 12.0));
            ui.put(at, |ui: &mut Ui| ui::skeleton(ui, at.size()));
        }
        Some((s, level)) => {
            let color = if level.is_some() { P.strong } else { P.muted };
            let g = ui::text_in(ui, s, theme::mono(13.0), color, 130.0, 1);
            right -= g.size().x;
            ui.painter().galley(pos2(right, r.center().y - g.size().y / 2.0), g, color);
            if let Some(v) = level {
                let track = Rect::from_min_max(pos2(r.left() + 42.0, r.bottom() - 9.0), pos2(r.right() - 14.0, r.bottom() - 6.5));
                let part = ui::calm(ui, resp.id.with("level"), (v / 300.0).clamp(0.01, 1.0) as f32);
                ui.painter().rect_filled(track, 2.0, P.line);
                ui.painter().rect_filled(track.with_max_x(track.left() + track.width() * part), 2.0, tint(net::rank(v, net::PING)));
            }
        }
    }
    let g = ui::text_in(ui, name, theme::medium(13.0), P.text, right - r.left() - 52.0, 1);
    ui.painter().galley(pos2(r.left() + 42.0, r.center().y - g.size().y / 2.0), g, P.text);
    resp
}

// ---------------------------------------------------------------- live

/// An answer on the clock of the page, in milliseconds. `None`: it never came.
type Reading = (f64, Option<f64>);

/// What the thread of the live view tells.
enum Beat {
    /// The adapter that carries the internet now.
    Here(Option<Box<Adapter>>),
    Router(Instant, Option<f64>),
    Server(Instant, Option<f64>),
    /// The server is silent: whether others answer.
    Rest(bool),
    Wrong(Say),
}

/// The page was on screen a moment ago. One that is minimized or behind a game is not drawn, and nobody tells it so.
fn looked(seen: &AtomicU64, birth: Instant) -> bool {
    (birth.elapsed().as_millis() as u64).saturating_sub(seen.load(Relaxed)) < 2500
}
/// The same for both loops of `watch`, which ask at different moments: when one rests the other does too, or a window that was
/// away for three seconds would come back to half of the answers.
fn both(looked: impl Fn() -> bool + Sync) -> impl Fn() -> bool + Sync {
    let gone = AtomicBool::new(false);
    move || {
        if !gone.load(Relaxed) && !looked() {
            gone.store(true, Relaxed);
        }
        !gone.load(Relaxed)
    }
}
/// Where the measuring rested, the line stops and begins again: a second or two apart is an answer that was late.
fn rests(l: &[(f64, Option<f32>)]) -> Vec<(f64, Option<f32>)> {
    let mut all = Vec::with_capacity(l.len());
    for (n, x) in l.iter().enumerate() {
        if n > 0 && x.0 - l[n - 1].0 > 4.0 {
            all.push((l[n - 1].0 + 0.001, None));
        }
        all.push(*x);
    }
    all
}

/// Asks the router and the server once a second, until nobody listens or looks.
fn watch(out: &Out<Beat>, host: &str, tcp: bool, looked: &(dyn Fn() -> bool + Sync)) {
    let looked = both(looked);
    let every = |once: &mut dyn FnMut(Instant) -> bool| {
        while !out.stopped() && looked() {
            let at = Instant::now();
            if !once(at) {
                return;
            }
            std::thread::sleep(Duration::from_secs(1).saturating_sub(at.elapsed()));
        }
    };
    std::thread::scope(|s| {
        s.spawn(|| {
            let (mut n, mut gate) = (0u32, None);
            every(&mut |at| {
                // the PC may change from cable to Wi-Fi, or to another network
                if n % 10 == 0 {
                    let here = net::main_adapter().ok();
                    gate = here.as_ref().and_then(|a| a.gateways.iter().find_map(|g| g.parse::<Ipv4Addr>().ok()));
                    out.send(Beat::Here(here.map(Box::new)));
                }
                n += 1;
                gate.is_none_or(|ip| out.send(Beat::Router(at, net::probe(IpAddr::V4(ip), false).ok().flatten())))
            });
        });
        let (mut ip, mut lost) = (None, 0u32);
        every(&mut |at| {
            let to = match ip.map_or_else(|| net::resolve(host), Ok) {
                Ok(i) => *ip.insert(i),
                Err(e) => return out.send(Beat::Wrong(e)), // without internet no name is found: it asks again
            };
            match net::probe(to, tcp) {
                Ok(v) => {
                    lost = if v.is_some() { 0 } else { lost + 1 };
                    if lost % 10 == 2 {
                        out.send(Beat::Rest(["1.1.1.1", "8.8.8.8", "2606:4700:4700::1111"].into_iter().any(|o| o != host && net::quick(o, false).is_some())));
                    }
                    out.send(Beat::Server(at, v))
                }
                Err(e) => {
                    out.send(Beat::Wrong(e));
                    false
                }
            }
        });
    });
}

struct Live {
    host: String,
    tcp: bool,
    work: Stream<Beat>,
    birth: Instant,
    /// Last time it was drawn, in ms of that clock.
    seen: Arc<AtomicU64>,
    /// When it was paused, on that clock.
    paused: Option<f64>,
    here: Option<Option<Box<Adapter>>>,
    router: Vec<Reading>,
    server: Vec<Reading>,
    rest: bool,
    wrong: Option<Say>,
    /// The chart goes back ten minutes, and not two.
    long: bool,
    /// Time to each of `SERVERS`; the inner one is empty when it did not answer.
    times: [Option<Option<f64>>; SERVERS.len()],
    round: Stream<(usize, Option<f64>)>,
    /// Another address being typed, and whether by TCP.
    own: Option<(String, bool)>,
}
impl Default for Live {
    fn default() -> Self {
        Self { host: SERVERS[0].1.into(), tcp: false, work: Stream::default(), birth: Instant::now(), seen: Arc::default(), paused: None, here: None, router: vec![], server: vec![], rest: false, wrong: None, long: false, times: [None; SERVERS.len()], round: Stream::default(), own: None }
    }
}
fn push(l: &mut Vec<Reading>, r: Reading) {
    if l.len() == KEEP {
        l.remove(0);
    }
    l.push(r);
}
/// The last answers, as the statistics take them.
fn last(l: &[Reading], n: usize) -> Vec<Option<f64>> {
    l[l.len().saturating_sub(n)..].iter().map(|r| r.1).collect()
}
/// What it takes now; one lost answer does not empty it.
fn latest(l: &[Reading]) -> Option<f64> {
    l.iter().rev().take(3).find_map(|r| r.1)
}
/// A red mark for each answer that never came, `tall` high, at the second it was asked for. As a line of the chart it moves with
/// the others.
fn marks(l: &[(f64, Option<f32>)], tall: f32) -> Vec<(f64, Option<f32>)> {
    l.iter().flat_map(|(at, v)| if v.is_some() { vec![(*at, None)] } else { vec![(*at, Some(0.0)), (*at + 0.001, Some(tall)), (*at + 0.002, None)] }).collect()
}

/// Icon and colour, the state in a few words, and what it means.
fn verdict(t: &I18n, h: Health, server: &Stats, router: &Stats, name: &str) -> (&'static str, Color32, String, String) {
    let loss = |s: &Stats| format!("{}%", t.num(s.loss, usize::from(s.loss < 9.95)));
    let (icon, color, title, line) = match h {
        Health::Reading => ("Activity", P.soft, t.tx("Medindo a conexão", "Measuring the connection"), t.tx("Perguntando ao roteador e à internet.", "Asking the router and the internet.").to_string()),
        Health::Off => ("XCircle", P.bad, t.tx("Sem conexão", "No connection"), t.tx("Nenhum adaptador está ligado à internet. Confira o cabo ou o Wi-Fi.", "No adapter is connected to the internet. Check the cable or the Wi-Fi.").into()),
        Health::Silent { router: true } => ("XCircle", P.bad, t.tx("Sem internet", "No internet"), t.tx("O roteador responde, mas nada depois dele. O problema está no modem ou no provedor.", "The router answers, but nothing after it does. The problem is in the modem or the provider.").into()),
        Health::Silent { router: false } => ("XCircle", P.bad, t.tx("Nada responde", "Nothing answers"), t.tx("Nem o roteador respondeu. Confira o cabo ou o Wi-Fi, e reinicie o roteador.", "Not even the router answered. Check the cable or the Wi-Fi, and restart the router.").into()),
        Health::Server => ("AlertTriangle", P.warn, t.tx("Este servidor não responde", "This server does not answer"), t.tx("O resto da internet funciona. O servidor está fora do ar ou ignora este tipo de teste.", "The rest of the internet works. The server is down or ignores this kind of test.").into()),
        Health::Losing { home: true } => ("AlertTriangle", P.bad, t.tx("Perdendo pacotes em casa", "Losing packets at home"), t.tx("{n} se perdem já até o roteador: sinal do Wi-Fi ou cabo.", "{n} get lost on the way to the router: Wi-Fi signal or cable.").replace("{n}", &loss(router))),
        Health::Losing { home: false } => ("AlertTriangle", P.bad, t.tx("Perdendo pacotes", "Losing packets"), t.tx("{n} se perdem depois do roteador. Em jogos isso aparece como engasgo.", "{n} get lost after the router. In games this shows up as stutter.").replace("{n}", &loss(server))),
        Health::Shaky { home } => {
            let n = ms(t, server.jitter.unwrap_or(0.0));
            let why = if home { t.tx("A resposta varia {n}, já até o roteador: sinal do Wi-Fi ou cabo.", "The answer varies by {n}, already up to the router: Wi-Fi signal or cable.") } else { t.tx("A resposta varia {n}. Costuma ser alguém baixando ou enviando na mesma rede.", "The answer varies by {n}. It is often somebody downloading or uploading on the same network.") };
            ("AlertTriangle", P.warn, t.tx("Conexão instável", "Unsteady connection"), why.replace("{n}", &n))
        }
        Health::Fine(rank) => {
            let title = [t.tx("Conexão ótima", "Great connection"), t.tx("Conexão boa", "Good connection"), t.tx("Resposta um pouco demorada", "Somewhat late answers"), t.tx("Resposta demorada", "Late answers")][rank.min(3)];
            let steady = if server.sent < 20 && server.loss > 0.0 {
                t.tx("{ms} até {name}. Uma resposta se perdeu até agora.", "{ms} to {name}. One answer was lost so far.").to_string()
            } else if server.loss > 0.0 { t.tx("{ms} até {name}, com {n} de perda.", "{ms} to {name}, with {n} lost.").replace("{n}", &loss(server)) } else { t.tx("{ms} até {name}, estável e sem perdas.", "{ms} to {name}, steady and with nothing lost.").into() };
            let far = if rank > 1 { t.tx(" Quanto mais longe o servidor, mais demora: isso não é defeito.", " The farther the server, the longer it takes: that is not a fault.") } else { "" };
            (if rank < 2 { "CheckCircle" } else { "Info" }, if rank < 2 { P.ok } else { P.warn }, title, steady.replace("{ms}", &ms(t, server.median.unwrap_or(0.0))).replace("{name}", name) + far)
        }
    };
    (icon, color, title.into(), line)
}

impl Live {
    fn now(&self) -> f64 {
        self.birth.elapsed().as_secs_f64()
    }
    fn server(&self) -> Option<usize> {
        SERVERS.iter().position(|s| s.1 == self.host && s.2 == self.tcp)
    }
    /// Its name: the one of the list, or the address.
    fn name(&self) -> &str {
        self.server().map_or(&self.host, |n| SERVERS[n].0)
    }
    /// Follows another server.
    fn aim(&mut self, host: &str, tcp: bool) {
        self.work.stop();
        (self.host, self.tcp, self.server, self.rest, self.wrong, self.paused) = (host.into(), tcp, vec![], false, None, None);
    }
    fn measure(&mut self, ctx: &egui::Context) {
        self.times = [None; SERVERS.len()];
        self.round.start(ctx, |out| std::thread::scope(|s| {
            for (n, x) in SERVERS.iter().enumerate() {
                s.spawn(move || out.send((n, net::quick(x.1, x.2))));
            }
        }));
    }
    fn poll(&mut self) {
        for b in self.work.poll() {
            let on = |at: Instant| at.saturating_duration_since(self.birth).as_secs_f64();
            match b {
                Beat::Here(a) => self.here = Some(a),
                Beat::Router(at, v) => push(&mut self.router, (on(at), v)),
                Beat::Server(at, v) => {
                    push(&mut self.server, (on(at), v));
                    (self.rest, self.wrong) = (self.rest && v.is_none(), None);
                }
                Beat::Rest(r) => self.rest = r,
                Beat::Wrong(e) => self.wrong = Some(e),
            }
        }
        if self.work.died() {
            self.wrong.get_or_insert_with(internal);
        }
        for (n, v) in self.round.poll() {
            self.times[n] = Some(v);
        }
    }
    /// It measures by itself while somebody looks, and begins again when the window is back.
    fn go_on(&mut self, ctx: &egui::Context) {
        self.seen.store(self.birth.elapsed().as_millis() as u64, Relaxed);
        if self.here.is_none() && !self.round.running() && self.times == [None; SERVERS.len()] {
            self.measure(ctx);
        }
        if self.paused.is_none() && self.wrong.is_none() && !self.work.running() {
            let (host, tcp, seen, birth) = (self.host.clone(), self.tcp, self.seen.clone(), self.birth);
            self.work.start(ctx, move |out| watch(out, &host, tcp, &|| looked(&seen, birth)));
        }
        if self.work.running() {
            ctx.request_repaint_after(Duration::from_secs(1)); // a slow answer draws nothing, and that is not somebody who left
        }
    }

    fn show(&mut self, ui: &mut Ui, cx: &Cx) {
        let t = cx.t;
        if let Some(e) = self.wrong.clone() {
            ui.horizontal_top(|ui| {
                ui::at_right(ui, |ui| if !self.work.running() && ui::act(ui, "RefreshCw", t.tx("Tentar de novo", "Try again"), true).clicked() {
                    self.wrong = None;
                });
                ui.vertical(|ui| ui::notice(ui, P.bad, e.of(t)));
            });
        }
        self.hero(ui, cx);
        self.chart(ui, t);
        self.servers(ui, t);
    }

    fn hero(&self, ui: &mut Ui, cx: &Cx) {
        let t = cx.t;
        let (router, server) = (last(&self.router, 120), last(&self.server, 120));
        let there = self.here.as_ref().is_none_or(Option::is_some);
        let h = net::health(there, &router, &server, self.rest);
        let (r, s) = (net::stats(&router), net::stats(&server));
        let (icon, color, title, line) = verdict(t, h, &s, &r, self.name());
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui::at_right(ui, |ui| {
                    // what this PC itself is using, which is the usual reason for a late answer
                    let rates = { let g = cx.sensors.shared.lock().unwrap_or_else(|e| e.into_inner()); [Metric::NetUp, Metric::NetDown].map(|m| g.1.average(m, 3.0)) };
                    for (v, icon, name) in [(rates[0], "Upload", t.tx("Enviando agora", "Sending now")), (rates[1], "Download", t.tx("Baixando agora", "Receiving now"))] {
                        if let Some(v) = v {
                            let r = ui.label(RichText::new(format!("{}/s", t.bytes(f64::from(v)))).font(theme::mono(12.0)).color(P.soft));
                            ui::icon(ui, icon, 13.0, P.muted);
                            r.on_hover_text(name);
                            ui.add_space(6.0);
                        }
                    }
                });
                if h == Health::Reading && self.paused.is_none() { ui::spinner(ui) } else { ui::icon(ui, icon, 20.0, color) };
                ui.label(RichText::new(title).font(theme::display(21.0)).color(P.strong));
            });
            ui.add(egui::Label::new(RichText::new(line).color(P.soft)).wrap());
            ui.add_space(12.0);
            let a = self.here.iter().flatten().next();
            let ip = a.and_then(|a| a.ips.iter().find(|i| i.contains('.'))).map_or("", |i| i.split('/').next().unwrap_or(""));
            let gate = a.and_then(|a| a.gateways.iter().find(|g| g.contains('.'))).map_or("", String::as_str);
            let wifi = a.is_some_and(|a| a.wifi);
            // without a router of its own it is a VPN or another network made by a program
            let middle = match a {
                Some(a) if gate.is_empty() => Stop { icon: "Shield", tint: P.sky, name: &a.name, line: t.tx("VPN ou rede virtual", "VPN or virtual network") },
                _ => Stop { icon: if wifi { "Radio" } else { "Network" }, tint: P.sky, name: t.tx("Roteador", "Router"), line: gate },
            };
            let about = a.map_or(String::new(), |a| match &a.signal {
                Some(s) => format!("Wi-Fi {}%", s.percent),
                None if wifi => "Wi-Fi".into(),
                None if gate.is_empty() => String::new(),
                None if a.mbps > 0.0 => format!("{} {}", t.tx("Cabo", "Cable"), mbps(t, a.mbps)),
                None => t.tx("Cabo", "Cable").into(),
            });
            let silent = |l: &[Option<f64>]| l.len() >= 3 && l[l.len() - 3..].iter().all(Option::is_none);
            let state = |s: &Stats, rest: Color32| if s.sent >= 20 && s.loss > net::LOSS[2] || s.jitter.is_some_and(|j| j > net::JITTER[1]) && s.got >= 10 { P.warn } else { rest };
            // a router that never answers a ping is only quiet; what is beyond it says whether it works
            let quiet = silent(&router) && !silent(&server);
            let mute = t.tx("sem resposta", "no answer");
            let leg = |l: &[Reading], cut: bool| if cut { mute.to_string() } else { latest(l).map_or(String::new(), |v| ms(t, v)) };
            let legs = [
                Leg { took: if quiet { String::new() } else { leg(&self.router, !there || silent(&router)) }, about, tint: state(&r, P.sky), cut: !there || silent(&router) && !quiet },
                Leg { took: leg(&self.server, !there || silent(&server)), about: if self.tcp { "TCP 443".into() } else { String::new() }, tint: state(&s, part::net()), cut: !there || silent(&server) },
            ];
            let end = self.server().map_or("Globe", |n| SERVERS[n].3);
            let stops = [Stop { icon: "Monitor", tint: P.soft, name: t.tx("Este PC", "This PC"), line: ip }, middle, Stop { icon: end, tint: part::net(), name: self.name(), line: if self.server().is_none_or(|n| n > 2) { "" } else { &self.host } }];
            let fresh = self.server.last().filter(|_| self.paused.is_none()).map_or(9.0, |r| self.now() - r.0 - r.1.unwrap_or(0.0) / 1000.0);
            way(ui, &stops, &legs, fresh as f32);
        });
    }

    fn chart(&mut self, ui: &mut Ui, t: &I18n) {
        let n = if self.long { 600 } else { 120 };
        let shown = last(&self.server, n);
        let (s, r) = (net::stats(&shown), net::stats(&last(&self.router, n)));
        let numbers = |ui: &mut Ui| self::numbers(ui, t, &s, &r);
        let mut long = self.long;
        let tall = if ui.available_width() < 820.0 { 170.0 } else { 3.0 * 88.0 + 20.0 - 34.0 - 40.0 };
        let line = |ui: &mut Ui| ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui::at_right(ui, |ui| {
                    ui::choice(ui, &mut long, true, "10 min");
                    ui::choice(ui, &mut long, false, "2 min");
                    ui::tip(ui, &format!("{} {}", t.t("netx.liveHelp"), t.tx("As marcas vermelhas são respostas que não voltaram.", "The red marks are answers that never came back.")));
                });
                legend(ui, part::net(), self.name(), &latest(&self.server).map_or(String::new(), |v| ms(t, v)));
                if r.got > 0 {
                    ui.add_space(8.0);
                    legend(ui, P.sky, t.tx("Roteador", "Router"), &latest(&self.router).map_or(String::new(), |v| ms(t, v)));
                }
            });
            ui.add_space(8.0);
            let (at, resp) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
            resp.widget_info(|| WidgetInfo::labeled(Role::Image, true, t.t("netx.chart")));
            if self.server.is_empty() {
                ui.put(at, |ui: &mut Ui| ui::skeleton(ui, at.size()));
                return;
            }
            let points = |l: &[Reading]| l[l.len().saturating_sub(n + 12)..].iter().map(|r| (r.0, r.1.map(|v| v as f32))).collect::<Vec<_>>();
            let (server, router) = (points(&self.server), points(&self.router));
            let mark = server.iter().filter_map(|s| s.1).fold(8.0, f32::max) * 0.2517;
            let lost = marks(&server, mark);
            let say = |v: f32| if v == 0.0 || v == mark { t.tx("sem resposta", "no answer").into() } else { ms(t, f64::from(v)) };
            let look = Look { now: self.paused.unwrap_or_else(|| self.now()), seconds: n as f64, least: Some(20.0), limit: None, axis: true, say: &say };
            chart::paint(ui, at, &resp, t, &look, &[Line { samples: rests(&server), tint: part::net() }, Line { samples: rests(&router), tint: P.sky }, Line { samples: lost, tint: P.bad }]);
        });
        split(ui, line, numbers);
        self.long = long;
    }

    fn servers(&mut self, ui: &mut Ui, t: &I18n) {
        ui.add_space(6.0);
        heading(ui, t.tx("Tempo até cada servidor", "Time to each server"), t.tx("Clique em um para acompanhar no gráfico. Os dos jogos e das nuvens medem o tempo para abrir uma conexão, porque não respondem a ping.", "Click one to follow it in the chart. The ones of games and clouds measure the time to open a connection, because they do not answer a ping."), |ui| {
            if ui::again(ui, t, self.round.running()) {
                self.measure(ui.ctx());
            }
        });
        let chosen = self.server();
        let now = latest(&self.server).map(|v| (ms(t, v), v));
        let mut to = None;
        ui::grid(ui, 236.0, SERVERS.len() + 1, |ui, n| {
            let on = chosen == Some(n) || n == SERVERS.len() && chosen.is_none();
            let live = now.as_ref().filter(|_| on).map(|(s, v)| (s.as_str(), Some(*v)));
            let Some((name, host, tcp, icon, group)) = SERVERS.get(n) else {
                let r = spot(ui, if on { "Target" } else { "Plus" }, if on { &self.host } else { t.tx("Outro servidor", "Another server") }, on, live.or(Some(("", None))));
                if r.clicked() {
                    self.own = if self.own.is_none() { Some((if on { self.host.clone() } else { String::new() }, on && self.tcp)) } else { None };
                }
                return;
            };
            let time = self.times[n].map(|v| v.map_or((t.t("netx.noReply").to_string(), None), |v| (ms(t, v), Some(v))));
            let time = live.or(time.as_ref().map(|(s, v)| (s.as_str(), *v)));
            if spot(ui, icon, name, on, time).on_hover_text(t.t(group)).clicked() && !on {
                to = Some((host.to_string(), *tcp));
            }
        });
        if let Some((text, tcp)) = &mut self.own {
            ui.horizontal_wrapped(|ui| {
                let enter = field(ui, t.t("net.hostIp"), text, 240.0, true);
                ui::choice(ui, tcp, false, t.t("netx.mode.icmp"));
                ui::choice(ui, tcp, true, t.t("netx.mode.tcp"));
                if (ui::go(ui, "Activity", t.tx("Acompanhar", "Follow"), !text.trim().is_empty()).clicked() || enter) && !text.trim().is_empty() {
                    to = Some((text.trim().to_string(), *tcp));
                }
            });
        }
        if let Some((host, tcp)) = to {
            self.aim(&host, tcp);
            self.own = None;
        }
    }
}

/// The numbers beside the chart, for the time it shows.
fn numbers(ui: &mut Ui, t: &I18n, s: &Stats, router: &Stats) {
    // three silent answers in a row are an answer too
    if s.got == 0 && s.sent < 3 {
        return ui::grid(ui, 150.0, 6, |ui, _| _ = ui::skeleton(ui, vec2(ui.available_width(), 88.0)));
    }
    let some = |v: Option<f64>| v.map_or("--".into(), |v| ms(t, v));
    let (ping, jitter, loss) = (net::rank(s.avg.unwrap_or(0.0), net::PING), net::rank(s.jitter.unwrap_or(0.0), net::JITTER), net::rank(s.loss, net::LOSS));
    let state = |rank: usize| if rank < 2 { part::net() } else { tint(rank) };
    let lost = format!("{} {} {}", s.sent - s.got, t.tx("de", "of"), s.sent);
    let p95 = format!("95%: {}", some(s.p95));
    let near = if router.got > 0 { some(router.avg) } else { t.tx("quieto", "quiet").into() };
    let cells = [
        ("Activity", state(ping), t.t("netx.avg"), some(s.avg), if s.got == 0 { t.tx("sem resposta", "no answer") } else if ping == 3 { t.tx("alto", "high") } else { word(t, ping) }),
        ("ArrowDownUp", state(jitter), t.t("netx.jitter"), some(s.jitter), if s.jitter.is_none() { "" } else { word(t, jitter) }),
        ("Ban", state(loss), t.t("netx.loss"), format!("{}%", t.num(s.loss, usize::from(s.loss > 0.0 && s.loss < 9.95))), if s.loss > 0.0 { &lost } else { word(t, 0) }),
        ("TrendingUp", part::net(), t.tx("Pior", "Worst"), some(s.max), &p95),
        ("TrendingDown", part::net(), t.tx("Melhor", "Best"), some(s.min), t.tx("a mais rápida", "the fastest")),
        ("Network", P.sky, t.tx("Até o roteador", "To the router"), near, t.tx("em média", "on average")),
    ];
    ui::grid(ui, 150.0, cells.len(), |ui, n| {
        let (icon, tint, label, value, detail) = &cells[n];
        ui::metric(ui, ui::Metric { icon, tint: *tint, label, value, detail, level: None, alarm: false, link: false });
    });
}

// ---------------------------------------------------------------- the page

enum Step {
    At(Speed),
    End(Result<Speed, Say>),
}
enum Load {
    At(u8, Option<f64>),
    End(Box<Result<Bloat, Say>>),
}

pub struct Tools {
    tab: Tab,
    live: Live,
    drops: Drops,

    route_host: String,
    trace: Stream<Result<Hop, Say>>,
    hops: Vec<Hop>,
    /// The host of the path on screen.
    traced: Option<String>,
    /// The person stopped it midway: what is missing is not a fault of the server.
    cut: bool,
    mtu_job: Job<Result<(u16, u32), Say>>,
    mtu: Option<(u16, u32)>,

    test: Stream<Step>,
    speed: Option<Speed>,
    past_job: Job<Vec<Ran>>,
    past: Option<Vec<Ran>>,
    metered_job: Job<bool>,
    metered: Option<bool>,
    load: Stream<Load>,
    /// Which part of the test under load is going on, and its last ping.
    under: (u8, Option<f64>),
    bloat: Option<Bloat>,

    dns_job: Job<net::DnsNow>,
    dns_now: Option<net::DnsNow>,
    dns: Stream<(usize, Option<f64>)>,
    /// Time of each of `net::DNS`; the inner one is empty when it did not answer well.
    times: Vec<Option<Option<f64>>>,
    /// The one being applied.
    chosen: usize,

    port_host: String,
    ports: String,
    scan: Stream<Result<(u16, Port), Say>>,
    asked: usize,
    found: Vec<(u16, Port)>,

    adapters_job: Job<Result<Vec<Adapter>, Say>>,
    adapters: Option<Vec<Adapter>>,
    state_job: Job<Result<(State, Vec<String>), Say>>,
    state: Option<State>,
    /// Tweaks with something to give back.
    saved: Vec<String>,
    exe: String,

    /// The change being made, by its button.
    acting: &'static str,
    act: Job<Done>,
    msg: Option<Done>,
    ask: Option<Ask>,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            tab: Tab::Live,
            live: Live::default(),
            drops: Drops::default(),
            route_host: SERVERS[0].1.into(),
            trace: Stream::default(),
            hops: vec![],
            traced: None,
            cut: false,
            mtu_job: Job::default(),
            mtu: None,
            test: Stream::default(),
            speed: None,
            past_job: Job::default(),
            past: None,
            metered_job: Job::default(),
            metered: None,
            load: Stream::default(),
            under: (0, None),
            bloat: None,
            dns_job: Job::default(),
            dns_now: None,
            dns: Stream::default(),
            times: vec![],
            chosen: 0,
            port_host: "127.0.0.1".into(),
            ports: COMMON.into(),
            scan: Stream::default(),
            asked: 0,
            found: vec![],
            adapters_job: Job::default(),
            adapters: None,
            state_job: Job::default(),
            state: None,
            saved: vec![],
            exe: String::new(),
            acting: "",
            act: Job::default(),
            msg: None,
            ask: None,
        }
    }
}

/// Result of a job into its place, error into the message.
fn take<T: Send + 'static>(job: &mut Job<Result<T, Say>>, msg: &mut Option<Done>) -> Option<T> {
    match job.poll()? {
        Ok(Ok(v)) => return Some(v),
        Ok(Err(e)) => *msg = Some(Err(e)),
        Err(()) => *msg = Some(Err(internal())),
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
        self.live.poll();
        for h in self.trace.poll() {
            match h {
                Ok(h) => self.hops.push(h),
                Err(e) => (self.msg, self.traced) = (Some(Err(e)), None),
            }
        }
        if let Some(v) = take(&mut self.mtu_job, &mut self.msg) {
            self.mtu = Some(v);
        }
        for s in self.test.poll() {
            match s {
                Step::At(s) => self.speed = Some(s),
                Step::End(Ok(s)) => {
                    let l = self.past.get_or_insert_default();
                    net::add_ran(l, &s, chrono::Utc::now().timestamp());
                    net::save_ran(l);
                    self.speed = Some(s);
                }
                Step::End(Err(e)) => (self.speed, self.msg) = (None, Some(Err(e))),
            }
        }
        for l in self.load.poll() {
            match l {
                Load::At(n, v) => self.under = (n, v.or(self.under.1)),
                Load::End(r) => match *r {
                    Ok(b) => self.bloat = Some(b),
                    Err(e) => self.msg = Some(Err(e)),
                },
            }
        }
        for (n, v) in self.dns.poll() {
            self.times[n] = Some(v);
        }
        for p in self.scan.poll() {
            match p {
                Ok(p) => self.found.insert(self.found.partition_point(|x| x.0 < p.0), p),
                Err(e) => (self.msg, self.asked) = (Some(Err(e)), 0),
            }
        }
        if self.trace.died() || self.test.died() || self.load.died() || self.dns.died() || self.scan.died() {
            self.msg.get_or_insert_with(|| Err(internal()));
        }
        if let Some(v) = self.past_job.poll() {
            self.past.get_or_insert(v.unwrap_or_default());
        }
        if let Some(v) = self.metered_job.poll() {
            self.metered = Some(v.unwrap_or(false));
        }
        if let Some(v) = take(&mut self.adapters_job, &mut self.msg) {
            self.adapters = Some(v);
        }
        if let Some(v) = self.dns_job.poll() {
            self.dns_now = Some(v.unwrap_or_default());
        }
        if let Some((v, saved)) = take(&mut self.state_job, &mut self.msg) {
            (self.state, self.saved) = (Some(v), saved);
        }
        if let Some(r) = self.act.poll() {
            self.msg = Some(r.unwrap_or_else(|()| Err(internal())));
            self.acting = "";
            self.adapters_job.start(ctx, net::adapters);
            self.dns_job.start(ctx, net::dns_now);
            if self.state.is_some() {
                self.read_state(ctx);
            }
        }
    }

    fn read_state(&mut self, ctx: &egui::Context) {
        self.state_job.start(ctx, || Ok((net::state()?, net::saved())));
    }

    /// What a part needs when it opens.
    fn open(&mut self, ctx: &egui::Context, tab: Tab) {
        // an error waits for the person to try again; the good news of a change that just ended does not
        let failed = self.msg.as_ref().is_some_and(Result::is_err);
        match tab {
            Tab::Speed => {
                if self.past.is_none() && !self.past_job.running() {
                    self.past_job.start(ctx, net::ran);
                }
                if self.metered.is_none() && !self.metered_job.running() {
                    self.metered_job.start(ctx, net::metered);
                }
            }
            Tab::Dns => {
                if self.dns_now.is_none() && !self.dns_job.running() {
                    self.dns_job.start(ctx, net::dns_now);
                }
                if self.times.is_empty() {
                    self.compare(ctx);
                }
            }
            Tab::Adapters if self.adapters.is_none() && !self.adapters_job.running() && !failed => self.adapters_job.start(ctx, net::adapters),
            Tab::Tweaks if self.state.is_none() && !self.state_job.running() && !failed => self.read_state(ctx),
            _ => {}
        }
    }

    // ------------------------------------------------------------ route

    fn trace(&mut self, ctx: &egui::Context) {
        let host = self.route_host.trim().to_string();
        (self.msg, self.hops, self.traced, self.cut) = (None, vec![], Some(host.clone()), false);
        self.trace.start(ctx, move |out| {
            let r = net::resolve(&host).and_then(|ip| net::trace(ip, 30, out.flag(), |h| _ = out.send(Ok(h))));
            if let Err(e) = r {
                out.send(Err(e));
            }
        });
    }

    fn route(&mut self, ui: &mut Ui, t: &I18n) {
        let running = self.trace.running();
        let mut go = false;
        ui::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let host = !self.route_host.trim().is_empty();
                go = field(ui, t.t("net.hostIp"), &mut self.route_host, 260.0, !running) && host;
                if running {
                    if ui::act(ui, "Square", t.t("netx.stop"), true).clicked() {
                        self.trace.stop();
                        self.cut = true;
                    }
                    ui::spinner(ui);
                } else {
                    go |= ui::go(ui, "Route", t.tx("Traçar a rota", "Trace the route"), host).clicked();
                }
                ui::tip(ui, t.t("netx.traceEmpty"));
            });
        });
        if std::mem::take(&mut go) {
            self.trace(ui.ctx());
        }
        let mut hops = |ui: &mut Ui| {
            let Some(host) = &self.traced else {
                return ui::card(ui, |ui| ui::empty(ui, "Route", t.tx("O caminho até um servidor", "The way to a server"), t.tx("Mostra cada roteador entre este PC e o servidor, e onde o tempo aumenta.", "Shows every router between this PC and the server, and where the time grows."), |ui| {
                    if ui::act(ui, "Route", &format!("{} {}", t.tx("Traçar até", "Trace to"), self.route_host.trim()), !self.route_host.trim().is_empty()).clicked() {
                        go = true;
                    }
                }));
            };
            way_of(ui, t, &self.hops, host, running, self.cut);
        };
        let size = |ui: &mut Ui| ui::card(ui, |ui| {
            heading(ui, t.tx("Tamanho do pacote", "Packet size"), t.t("netx.mtuHelp"), |_| {});
            match self.mtu {
                Some((m, _)) => {
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(m.to_string()).font(theme::mono(30.0)).color(P.strong));
                        ui::badge(ui, if m == 1500 { t.tx("padrão", "standard") } else { t.tx("menor", "smaller") }, if m == 1500 { P.ok } else { P.warn });
                    });
                    ui.add(egui::Label::new(RichText::new(t.t(if m == 1500 { "netx.mtuOk" } else { "netx.mtuLow" })).size(12.5).color(P.soft)).wrap());
                }
                None => _ = ui::help(ui, t.tx("O maior pacote (MTU) que chega inteiro ao servidor.", "The largest packet (MTU) that reaches the server whole.")),
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui::act(ui, "Package", t.tx("Medir o MTU", "Measure the MTU"), !self.mtu_job.running() && !self.route_host.trim().is_empty()).clicked() {
                    (self.msg, self.mtu) = (None, None);
                    let h = self.route_host.trim().to_string();
                    self.mtu_job.start(ui.ctx(), move || net::mtu(&h));
                }
                if self.mtu_job.running() {
                    ui::spinner(ui);
                }
            });
        });
        split(ui, &mut hops, size);
        if go && !running {
            self.trace(ui.ctx());
        }
    }

    // ------------------------------------------------------------ speed

    fn speed(&mut self, ui: &mut Ui, t: &I18n) {
        let (testing, loading) = (self.test.running(), self.load.running());
        if self.metered == Some(true) {
            ui::notice(ui, P.bad, t.tx("O Windows marca esta conexão como limitada: o teste pode consumir a sua franquia ou gerar cobrança.", "Windows marks this connection as metered: the test may use up your data plan or be charged."));
        }
        let old = self.past.as_ref().and_then(|p| p.first());
        // the last result stays on the dial until the next test
        let shown = self.speed.clone().or_else(|| old.map(|r| Speed { phase: 3, ping: r.ping, down: Some(r.down), up: Some(r.up) }));
        let s = shown.clone().unwrap_or_default();
        let mut start = false;
        ui::card(ui, |ui| ui.horizontal_top(|ui| {
            let (value, name, tint) = if testing && s.phase == 2 { (s.up, "Upload", P.violet) } else { (s.down, "Download", part::net()) };
            gauge(ui, t, value, name, tint, testing && s.phase == 0);
            ui.add_space(14.0);
            ui.vertical(|ui| {
                ui.add_space(4.0);
                let live = |n: u8| testing && s.phase == n;
                let cells = [
                    ("Activity", P.sky, "Ping", s.ping.map(|v| (ms(t, v), word(t, net::rank(v, net::PING)).to_string())), 0),
                    ("Download", part::net(), "Download", s.down.map(|v| (mbps(t, v), format!("50 GB {} {}", t.tx("em", "in"), lasts(t, 400_000.0 / v.max(0.01))))), 1),
                    ("Upload", P.violet, "Upload", s.up.map(|v| (mbps(t, v), format!("1 GB {} {}", t.tx("em", "in"), lasts(t, 8000.0 / v.max(0.01))))), 2),
                ];
                ui::grid(ui, 150.0, 3, |ui, n| {
                    let (icon, tint, label, value, phase) = &cells[n];
                    match value {
                        None if live(*phase) => _ = ui::skeleton(ui, vec2(ui.available_width(), 88.0)),
                        v => {
                            let (value, detail) = v.as_ref().map_or(("--", if testing { t.tx("a seguir", "next") } else { t.tx("ainda não medido", "not measured yet") }), |v| (&v.0, if live(*phase) { t.tx("medindo", "measuring") } else { &v.1 }));
                            ui::metric(ui, ui::Metric { icon, tint: *tint, label, value, detail, level: None, alarm: false, link: false });
                        }
                    }
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if testing {
                        if ui::act(ui, "Square", t.t("netx.stop"), true).clicked() {
                            self.test.stop();
                            self.speed = None;
                        }
                        ui::spinner(ui);
                    } else {
                        start = ui::play(ui, t.tx("Testar velocidade", "Test speed"), !loading).clicked();
                    }
                    ui.add(egui::Label::new(RichText::new(t.tx("Usa speed.cloudflare.com por 20 s e gasta uns 250 MB a cada 100 Mbps da conexão.", "Uses speed.cloudflare.com for 20 s and about 250 MB for every 100 Mbps of the connection.")).size(12.0).color(P.muted)).wrap());
                });
            });
        }));
        if start {
            (self.msg, self.speed) = (None, Some(Speed::default()));
            self.test.start(ui.ctx(), |out| {
                let r = net::speed(out.flag(), |s| _ = out.send(Step::At(s.clone())));
                out.send(Step::End(r));
            });
        }
        self.crowded(ui, t, testing);
        self.tests(ui, t);
    }

    /// Bufferbloat, in words that say what it is for.
    fn crowded(&mut self, ui: &mut Ui, t: &I18n, testing: bool) {
        let running = self.load.running();
        ui::card(ui, |ui| {
            heading(ui, t.tx("O ping aguenta a rede ocupada?", "Does the ping hold on a busy network?"), t.t("netx.bloatHelp"), |ui| {
                if running {
                    if ui::act(ui, "Square", t.t("netx.cancel"), true).clicked() {
                        self.load.stop();
                    }
                } else if ui::act(ui, "Gauge", t.tx("Testar com a rede cheia", "Test under load"), !testing).clicked() {
                    (self.msg, self.bloat, self.under) = (None, None, (0, None));
                    // the test needs a server that answers a ping
                    let host = if self.live.tcp { SERVERS[0].1.to_string() } else { self.live.host.clone() };
                    self.load.start(ui.ctx(), move |out| {
                        let r = net::bloat(&host, out.flag(), |n, v| _ = out.send(Load::At(n, v)));
                        out.send(Load::End(Box::new(r)));
                    });
                }
            });
            if running {
                let (n, v) = self.under;
                ui.horizontal(|ui| {
                    ui::spinner(ui);
                    let what = [t.tx("Medindo com a rede parada", "Measuring at rest"), t.tx("Medindo enquanto baixa a toda velocidade", "Measuring while it downloads at full speed"), t.tx("Medindo enquanto envia a toda velocidade", "Measuring while it uploads at full speed")][usize::from(n.min(2))];
                    ui.label(what);
                    if let Some(v) = v {
                        ui.label(RichText::new(ms(t, v)).font(theme::mono(13.0)).color(P.strong));
                    }
                });
                return;
            }
            let Some(b) = &self.bloat else {
                ui::help(ui, t.tx("Mede o ping enquanto o DarkHub baixa e envia o máximo que a conexão aguenta. Leva uns 30 s e gasta por volta do mesmo que o teste de velocidade.", "Measures the ping while DarkHub downloads and uploads as much as the connection can take. It takes about 30 s and uses about as much data as the speed test."));
                return;
            };
            let g = net::grade(b.added, b.lost);
            let step = ["A+", "A", "B", "C", "D", "F"].iter().position(|x| *x == g).unwrap_or(5);
            let c = tint([0, 0, 2, 3, 3, 3][step]);
            ui.horizontal_top(|ui| {
                ui::ring(ui, 104.0, Some(1.0 - step as f32 * 0.18), c, t.t("netx.grade"), g);
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    let some = |v: Option<f64>| v.map_or("--".into(), |v| ms(t, v));
                    let jitter = b.down.0.jitter.into_iter().chain(b.up.0.jitter).reduce(f64::max);
                    let cells = [
                        ("Pause", P.soft, t.tx("Rede parada", "At rest"), some(b.idle.median), String::new()),
                        ("Download", part::net(), t.tx("Baixando", "Downloading"), some(b.down.0.median), mbps(t, b.down.1)),
                        ("Upload", P.violet, t.tx("Enviando", "Uploading"), some(b.up.0.median), mbps(t, b.up.1)),
                        ("TrendingUp", c, t.t("netx.added"), format!("+{}", ms(t, b.added)), format!("{} {}", t.t("netx.jitter"), some(jitter))),
                        ("Ban", if b.lost > 3.0 { P.bad } else { part::net() }, t.t("netx.loss"), format!("{}%", t.num(b.lost, usize::from(b.lost > 0.0))), t.tx("com a rede cheia", "under load").into()),
                    ];
                    ui::grid(ui, 128.0, cells.len(), |ui, n| {
                        let (icon, tint, label, value, detail) = &cells[n];
                        ui::metric(ui, ui::Metric { icon, tint: *tint, label, value, detail, level: None, alarm: false, link: false });
                    });
                });
            });
            ui.label(t.t(if g.starts_with('A') { "netx.bloatGood" } else { "netx.bloatBad" }));
        });
    }

    /// The tests of before.
    fn tests(&mut self, ui: &mut Ui, t: &I18n) {
        let Some(l) = self.past.as_ref().filter(|l| !l.is_empty()) else { return };
        ui.add_space(6.0);
        heading(ui, t.tx("Testes anteriores", "Previous tests"), "", |ui| {
            if ui::act(ui, "Trash2", t.tx("Limpar", "Clear"), true).clicked() {
                self.ask = Some(Ask::Forget);
            }
        });
        let top = l.iter().map(|r| r.down.max(r.up)).fold(1.0, f64::max);
        for r in l {
            let (at, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
            let p = ui.painter();
            let say = |x: f32, s: &str, font: FontId, c: Color32| {
                let g = ui::text_in(ui, s, font, c, 170.0, 1);
                let wide = g.size().x;
                p.galley(pos2(x, at.center().y - g.size().y / 2.0), g, c);
                wide
            };
            say(at.left() + 4.0, &when(t, r.at), theme::mono(12.0), P.soft);
            let rest = Rect::from_min_max(pos2(at.left() + 150.0, at.top()), at.max);
            let wide = ((rest.width() - 90.0) / 2.0).max(60.0);
            for (n, (v, icon, tint)) in [(r.down, "Download", part::net()), (r.up, "Upload", P.violet)].into_iter().enumerate() {
                let x = rest.left() + wide * n as f32;
                ui::icon_at(ui, icon, pos2(x + 7.0, at.center().y), 13.0, tint);
                let text = say(x + 20.0, &mbps(t, v), theme::mono(12.5), P.strong).max(78.0);
                let track = Rect::from_center_size(pos2(0.0, at.center().y), vec2(0.0, 4.0)).with_min_x(x + 30.0 + text).with_max_x(x + wide - 16.0);
                if track.width() > 20.0 {
                    p.rect_filled(track, 2.0, P.line);
                    p.rect_filled(track.with_max_x(track.left() + track.width() * (v / top) as f32), 2.0, tint.gamma_multiply(0.8));
                }
            }
            if let Some(v) = r.ping {
                say(at.right() - 76.0, &ms(t, v), theme::mono(12.0), P.soft);
            }
        }
    }

    // ------------------------------------------------------------ DNS

    fn compare(&mut self, ctx: &egui::Context) {
        self.times = vec![None; net::DNS.len()];
        self.dns.start(ctx, |out| net::dns_compare(|n, v| _ = out.send((n, v))));
    }

    fn dns(&mut self, ui: &mut Ui, t: &I18n) {
        let busy = self.act.running();
        let now = self.dns_now.clone().unwrap_or_default();
        let servers: Vec<String> = now.state.iter().flat_map(|s| s.servers.iter().chain(&s.six).cloned()).collect();
        let used = net::dns_in_use(&servers);
        let auto = t.tx("automático, do roteador ou do provedor", "automatic, from the router or the provider");
        ui::card(ui, |ui| ui.horizontal(|ui| {
            ui::at_right(ui, |ui| {
                if ui::again(ui, t, self.dns.running()) {
                    self.compare(ui.ctx());
                }
                if !now.undo.is_empty() {
                    let what = now.undo.iter().map(|s| if s.is_empty() { t.t("netx.dnsAuto") } else { s }).collect::<Vec<_>>().join("  ·  ");
                    if ui::act(ui, "Undo2", t.tx("Voltar ao anterior", "Go back"), !busy).on_hover_text(what).clicked() {
                        self.chosen = net::DNS.len();
                        self.run(ui.ctx(), "dns", net::dns_restore);
                    }
                }
            });
            ui::glyph(ui, "Globe", P.rose, 52.0);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add_space(4.0);
                let Some(s) = &now.state else {
                    if self.dns_now.is_some() { ui::section(ui, t.tx("Sem conexão com a internet", "No internet connection")) } else { _ = ui::skeleton(ui, vec2(220.0, 34.0)) }
                    return;
                };
                ui.horizontal(|ui| {
                    ui.label(RichText::new(used.map_or(if s.fixed { t.tx("DNS escolhido à mão", "DNS set by hand") } else { t.tx("DNS do provedor", "DNS of the provider") }, |n| net::DNS[n].name)).font(theme::semibold(16.0)).color(P.strong));
                    ui::badge(ui, t.tx("em uso", "in use"), P.ok);
                });
                let list = if servers.is_empty() { auto.to_string() } else { servers.join(", ") };
                ui.add(egui::Label::new(RichText::new(format!("{list}  ·  {}  ·  {}", s.adapter, t.t(if s.fixed { "netx.dnsStatic" } else { "netx.dnsAuto" }))).size(12.0).color(P.muted)).truncate());
            });
        }));
        if let Some(o) = &now.other {
            ui::notice(ui, P.warn, &t.tx("A internet está passando por {n}, que usa o próprio DNS. O que você escolher aqui vale para a placa de rede do PC e só tem efeito quando essa conexão for desligada.", "The internet is going through {n}, which uses its own DNS. What you choose here is for the PC's network card and only has effect once that connection is off.").replace("{n}", o));
        }
        ui.add_space(6.0);
        heading(ui, t.tx("Clique em um servidor para usar", "Click a server to use it"), &format!("{} {}", t.t("netx.dnsHelp"), t.tx("Os dois endereços de cada servidor são testados. A escolha e o desfazer são os mesmos do Otimizador.", "Both addresses of each server are tested. The choice and its undo are the same as in the Optimizer.")), |_| {});
        let got: Vec<f64> = self.times.iter().flatten().flatten().copied().collect();
        let (best, worst) = (got.iter().copied().reduce(f64::min), got.iter().copied().fold(1.0, f64::max));
        if !self.dns.running() && !self.times.is_empty() && got.is_empty() {
            ui::notice(ui, P.bad, t.tx("Nenhum servidor DNS respondeu. A porta 53 pode estar bloqueada nesta rede.", "No DNS server answered. Port 53 may be blocked on this network."));
        }
        let mut to = None;
        ui::grid(ui, 300.0, net::DNS.len(), |ui, n| {
            let time = self.times.get(n).copied().flatten();
            // which one is the fastest is only known at the end
            let fastest = !self.dns.running() && time.flatten().is_some() && time.flatten() == best;
            let r = server(ui, t, &net::DNS[n], time, worst, fastest, used == Some(n), busy && self.chosen == n);
            if r.clicked() && !busy && used != Some(n) {
                to = Some(n);
            }
        });
        if let Some(n) = to {
            self.chosen = n;
            self.run(ui.ctx(), "dns", move || net::dns_apply(net::DNS[n].ip));
        }
    }

    // ------------------------------------------------------------ ports

    fn doors(&mut self, ui: &mut Ui, t: &I18n) {
        let busy = self.scan.running();
        let mut go = false;
        ui::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let ready = !self.port_host.trim().is_empty() && !self.ports.trim().is_empty();
                go |= field(ui, t.t("net.hostIp"), &mut self.port_host, 180.0, !busy) && ready;
                go |= field(ui, t.tx("Portas", "Ports"), &mut self.ports, 260.0, !busy) && ready;
                if busy {
                    if ui::act(ui, "Square", t.t("netx.stop"), true).clicked() {
                        self.scan.stop();
                    }
                } else {
                    go |= ui::go(ui, "Plug", t.tx("Verificar", "Check"), ready).clicked();
                }
                ui::tip(ui, t.tx("Este teste vê as portas de dentro da sua rede. Ele não mostra se uma porta está aberta para a internet: isso depende do roteador e do provedor, e só um teste feito de fora responde.", "This test sees the ports from inside your network. It does not show whether a port is open to the internet: that depends on the router and the provider, and only a test made from outside can tell."));
            });
            ui.horizontal_wrapped(|ui| {
                for (name, list) in [(t.tx("Mais usadas", "Most used"), COMMON), ("Web", "80, 443, 3000, 5000, 8000, 8080, 8443"), (t.tx("Jogos", "Games"), "7777, 25565, 27015-27030"), (t.tx("Acesso remoto", "Remote access"), "22, 3389, 5900"), (t.tx("1 a 1024", "1 to 1024"), "1-1024")] {
                    if ui::pick(ui, self.ports == list, name).clicked() && !busy {
                        self.ports = list.into();
                    }
                }
            });
            ui::help(ui, t.tx("Aceita faixas, como 8000-8010. Verifique só máquinas suas ou com permissão.", "Accepts ranges, such as 8000-8010. Only check machines that are yours or that you may test."));
        });
        if go {
            self.look_at_ports(ui.ctx());
        }
        if self.asked == 0 {
            return ui::card(ui, |ui| ui::empty(ui, "Plug", t.tx("Quais portas respondem", "Which ports answer"), t.tx("Útil para saber se um servidor, um jogo ou o acesso remoto está funcionando.", "Useful to know whether a server, a game or the remote access is working."), |_| {}));
        }
        let n = |k| self.found.iter().filter(|p| p.1 == k).count();
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            for (k, word, c) in [(Port::Open, t.tx("abertas", "open"), P.ok), (Port::Closed, t.tx("fechadas", "closed"), P.soft), (Port::Silent, t.tx("sem resposta", "without an answer"), P.warn)] {
                if n(k) > 0 {
                    ui::badge(ui, &format!("{} {word}", n(k)), c);
                }
            }
            if busy {
                ui.add_space(6.0);
                ui::spinner(ui);
                ui::help(ui, &format!("{} {} {}", self.found.len(), t.tx("de", "of"), self.asked));
            }
        });
        if busy {
            let wide = ui.available_width();
            ui::bar(ui, self.found.len() as f32 / self.asked as f32, P.corona, wide);
        }
        let show = |ui: &mut Ui, l: &[&(u16, Port)]| ui::grid(ui, 158.0, l.len(), |ui, n| door(ui, t, *l[n]));
        let (open, rest): (Vec<_>, Vec<_>) = self.found.iter().partition(|p| p.1 == Port::Open);
        if self.asked <= 48 {
            show(ui, &[open, rest].concat());
        } else {
            show(ui, &open);
            if !busy && open.is_empty() {
                ui::help(ui, t.tx("Nenhuma porta aberta nessa faixa.", "No open port in that range."));
            }
            if !rest.is_empty() && !busy {
                ui::fold(t.tx("As outras", "The others")).show(ui, |ui| show(ui, &rest));
            }
        }
    }

    fn look_at_ports(&mut self, ctx: &egui::Context) {
        (self.msg, self.found, self.asked) = (None, vec![], 0);
        match net::parse_ports(&self.ports) {
            Err(e) => self.msg = Some(Err(e)),
            Ok(p) => {
                self.asked = p.len();
                let host = self.port_host.trim().to_string();
                self.scan.start(ctx, move |out| {
                    if let Err(e) = net::scan(&host, &p, out.flag(), |p, k| _ = out.send(Ok((p, k)))) {
                        out.send(Err(e));
                    }
                });
            }
        }
    }

    // ------------------------------------------------------------ adapters

    fn adapters(&mut self, ui: &mut Ui, t: &I18n) {
        let busy = self.act.running();
        let Some(v) = &self.adapters else {
            let failed = self.msg.as_ref().and_then(|m| m.as_ref().err());
            if ui::waiting(ui, t, failed.map(|e| e.of(t)), 2, 150.0) {
                self.msg = None;
            }
            return;
        };
        let (on, off): (Vec<_>, Vec<_>) = v.iter().partition(|a| a.up);
        if on.is_empty() {
            ui::card(ui, |ui| ui::empty(ui, "Network", t.tx("Nenhum adaptador conectado", "No adapter is connected"), t.tx("Ligue o cabo de rede ou entre em uma rede Wi-Fi.", "Plug in the network cable or join a Wi-Fi network."), |_| {}));
        }
        on.iter().for_each(|a| adapter(ui, t, a));
        ui.add_space(6.0);
        heading(ui, t.tx("Se a internet não funciona", "If the internet does not work"), "", |ui| {
            if busy {
                ui::spinner(ui);
            }
        });
        let fixes = [
            ("Eraser", t.tx("Limpar o cache de DNS", "Clear the DNS cache"), t.tx("Quando um site mudou de endereço e não abre.", "When a site changed its address and does not open.")),
            ("RefreshCw", t.tx("Renovar o endereço IP", "Renew the IP address"), t.tx("Pede outro endereço ao roteador. A internet cai por alguns segundos.", "Asks the router for a new address. The internet drops for a few seconds.")),
            ("Wrench", t.tx("Redefinir a rede", "Reset the network"), t.tx("Winsock e TCP/IP de volta ao padrão. Último recurso: pede para reiniciar.", "Winsock and TCP/IP back to default. Last resort: it needs a restart.")),
        ];
        let mut hit = None;
        ui.add_enabled_ui(!busy, |ui| ui::grid(ui, 300.0, fixes.len(), |ui, n| {
            let (icon, title, line) = fixes[n];
            if ui::tile(ui, icon, if n == 2 { P.bad } else { P.rose }, title, line, None).clicked() {
                hit = Some(n);
            }
        }));
        if !off.is_empty() {
            ui::fold(format!("{} ({})", t.tx("Desconectados", "Disconnected"), off.len())).show(ui, |ui| off.iter().for_each(|a| adapter(ui, t, a)));
        }
        match hit {
            Some(0) => self.run(ui.ctx(), "flush", net::flush_dns),
            Some(n) => self.ask = Some(if n == 1 { Ask::Renew } else { Ask::Reset }),
            None => {}
        }
    }

    // ------------------------------------------------------------ tweaks

    fn tweaks(&mut self, ui: &mut Ui, t: &I18n) {
        let Some(st) = self.state.clone() else {
            let failed = self.msg.as_ref().and_then(|m| m.as_ref().err());
            if ui::waiting(ui, t, failed.map(|e| e.of(t)), 5, 62.0) {
                self.msg = None;
            }
            return;
        };
        let on = !self.act.running() && !self.state_job.running();
        let each = |f: &dyn Fn(&net::AdapterState) -> String| match &st.adapters[..] {
            [a] => f(a),
            l => l.iter().map(|a| format!("{}: {}", a.name, f(a))).collect::<Vec<_>>().join("  ·  "),
        };
        let prop = |k: &str| each(&|a| a.props.get(k).map_or(t.t("netx.na").into(), |p| match if p.display.is_empty() { p.value.as_str() } else { p.display.as_str() } {
            // Windows gives the words of the driver, in its own language
            _ if k == "*FlowControl" && p.value == "0" => t.t("netx.off").into(),
            _ if k == "*FlowControl" && p.value == "1" => t.tx("Só ao enviar", "Sending only").into(),
            _ if k == "*FlowControl" && p.value == "2" => t.tx("Só ao receber", "Receiving only").into(),
            _ if k == "*FlowControl" && p.value == "3" => t.tx("Nos dois sentidos", "Both ways").into(),
            "Enabled" => t.t("netx.on").into(),
            "Disabled" => t.t("netx.off").into(),
            other => other.to_string(),
        }));
        let power = each(&|a| t.t(match a.power.as_str() { "Enabled" => "netx.on", "Disabled" => "netx.off", _ => "netx.na" }).into());
        let ecn = net::show(&st.tcp, "ecn");
        let qos = st.qos.iter().map(|q| net::show(q, "app")).collect::<Vec<_>>().join(", ");
        let rows = [
            (Tweak::Interrupts, "Zap", "im", t.tx("Cada pacote chega até 0,5 ms antes, com um pouco mais de processador.", "Every packet arrives up to 0.5 ms sooner, for a little more processor."), prop("*InterruptModeration")),
            (Tweak::Flow, "ArrowRightLeft", "fc", t.tx("Só ajuda se o roteador pausa a placa. Em troca, pacotes podem se perder.", "Only helps if the router pauses the card. In exchange, packets may be lost."), prop("*FlowControl")),
            (Tweak::Power, "Power", "ps", t.tx("Evita quedas depois de um tempo parado.", "Avoids drops after a while without use."), power),
            (Tweak::Ecn, "Route", "ecn", t.tx("Para downloads e sites, se o roteador tem SQM. Quase todo jogo usa UDP e não muda.", "For downloads and sites, if the router has SQM. Almost every game uses UDP and does not change."), match ecn.to_lowercase().as_str() { "enabled" => t.t("netx.on").into(), "disabled" => t.t("netx.off").into(), _ => ecn.clone() }),
            (Tweak::Qos, "Gamepad2", "qos", t.tx("Só tem efeito se o roteador respeitar a marca.", "Only has an effect if the router honours the mark."), if qos.is_empty() { t.t("netx.none").into() } else { qos }),
        ];
        // there must be a card that has it
        let has = |tw: Tweak| st.adapters.iter().any(|a| match tw {
            Tweak::Interrupts => a.props.contains_key("*InterruptModeration"),
            Tweak::Flow => a.props.contains_key("*FlowControl"),
            Tweak::Power => matches!(a.power.as_str(), "Enabled" | "Disabled"),
            Tweak::Ecn | Tweak::Qos => true,
        });
        let mut go: Option<(Tweak, Option<String>)> = None;
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 14.0;
            for (tw, icon, key, line, now) in rows {
                let saved = self.saved.iter().any(|s| s == tw.id());
                ui::setting(ui, icon, t.t(&format!("netx.tw.{key}")), line, |ui| {
                    if self.acting == tw.id() {
                        ui::spinner(ui);
                    }
                    if saved && ui::act(ui, "Undo2", t.t("netx.restore"), on).clicked() {
                        go = Some((tw, None));
                    }
                    match tw {
                        Tweak::Ecn => {
                            for (v, k) in [("Disabled", "netx.off"), ("Enabled", "netx.on")] {
                                if ui.add_enabled_ui(on && ecn != "--", |ui| ui::pick(ui, ecn.eq_ignore_ascii_case(v), t.t(k))).inner.clicked() && !ecn.eq_ignore_ascii_case(v) {
                                    go = Some((tw, Some(v.into())));
                                }
                            }
                        }
                        Tweak::Qos => {
                            if ui::act(ui, "Plus", t.t("netx.create"), on && net::exe_ok(&self.exe)).clicked() {
                                go = Some((tw, Some(self.exe.trim().into())));
                            }
                            crate::hinted(ui, egui::TextEdit::singleline(&mut self.exe).desired_width(110.0).margin(7), "cs2.exe");
                        }
                        // also when the value kept is of a card that is gone, or it was changed back elsewhere
                        _ if !saved || net::more(tw, &st) => {
                            if ui::act(ui, "Check", t.t("netx.apply"), on && has(tw)).clicked() {
                                go = Some((tw, Some(String::new())));
                            }
                        }
                        _ => {}
                    }
                    ui::tip(ui, t.t(&format!("netx.tw.{key}Desc")));
                    if tw != Tweak::Ecn {
                        let g = ui::text_in(ui, &now, theme::medium(10.5), P.soft, 200.0, 1);
                        let cut = g.elided;
                        let r = ui::badge(ui, g.text().get(..if cut { 28 } else { now.len() }).unwrap_or(&now), P.soft);
                        if cut {
                            r.on_hover_text(&now);
                        }
                    }
                });
            }
        });
        if let Some((tw, v)) = go {
            self.run(ui.ctx(), tw.id(), move || v.map_or_else(|| net::untweak(tw), |v| net::tweak(tw, &v)));
        }
        ui::help(ui, t.t("netx.tweaksHelp"));
        ui::fold(t.t("netx.stateTitle")).show(ui, |ui| {
            let mut rows = vec![];
            for a in &st.adapters {
                let nagle = t.t(if a.ack.as_u64() == Some(1) && a.nodelay.as_u64() == Some(1) { "netx.off" } else { "netx.default" });
                rows.push((format!("{} ({})", a.name, a.description), format!("{}  ·  MTU {}  ·  EEE {}  ·  Nagle {nagle}", a.speed, a.mtu, a.props.get("*EEE").map_or(t.t("netx.na"), |p| &p.display))));
            }
            rows.push(("TCP".into(), format!("ECN {ecn}  ·  Autotuning {}  ·  Timestamps {}", net::show(&st.tcp, "autotuning"), net::show(&st.tcp, "timestamps"))));
            rows.push(("Offload".into(), format!("RSS {}  ·  RSC {}", net::show(&st.offload, "rss"), net::show(&st.offload, "rsc"))));
            rows.push(("MMCSS".into(), format!("NetworkThrottlingIndex {}  ·  SystemResponsiveness {}", net::show(&st.mmcss, "throttling"), net::show(&st.mmcss, "responsiveness"))));
            rows.extend(st.qos.iter().map(|q| ("QoS".into(), format!("{}  ·  DSCP {}", net::show(q, "app"), net::show(q, "dscp")))));
            ui::facts(ui, "net-state", &rows);
            ui::help(ui, t.tx("Nagle, economia de energia da placa (EEE) e RSC mudam no Otimizador, área Rede: \"Resposta rápida do TCP\" e \"Pacotes sem espera (RSC)\". Limpar o DNS e redefinir a rede ficam na aba Adaptadores.", "Nagle, the power saving of the card (EEE) and RSC change in the Optimizer, Network area: \"Fast TCP replies\" and \"Packets without waiting (RSC)\". Flushing the DNS and resetting the network are in the Adapters tab."));
        });
    }

    fn questions(&mut self, ctx: &egui::Context, t: &I18n) {
        let Some(ask) = self.ask else { return };
        let (id, title, text, yes) = match ask {
            Ask::Renew => ("net-renew", t.tx("Renovar o endereço IP?", "Renew the IP address?"), t.tx("A internet cai por alguns segundos, ou por até quatro minutos se o roteador demorar. Chamadas e downloads em andamento param. Não feche o DarkHub no meio: o PC pode ficar sem endereço até você renovar de novo ou reiniciar.", "The internet drops for a few seconds, or up to four minutes if the router is slow. Calls and downloads in progress stop. Do not close DarkHub midway: the PC may be left without an address until you renew again or restart."), t.tx("Renovar", "Renew")),
            Ask::Reset => ("net-reset", t.t("netx.resetTitle"), t.tx("Volta a rede ao padrão de fábrica: remove componentes de rede de terceiros (algumas VPNs e antivírus precisam ser reinstalados). Se algum adaptador tiver IP ou DNS digitado à mão, só o Winsock é redefinido, para não apagar nada seu. Não pode ser desfeito e só vale depois de REINICIAR o Windows. Use apenas se a internet estiver quebrada.", "Returns the network to factory defaults: removes third-party network components (some VPNs and antivirus need to be reinstalled). If any adapter has an IP or DNS typed by hand, only Winsock is reset, so nothing of yours is erased. It cannot be undone and only takes effect after you RESTART Windows. Use it only if the internet is broken."), t.t("netx.resetConfirm")),
            Ask::ForgetDrops => ("net-forget-drops", t.tx("Apagar as quedas anotadas?", "Delete the drops written down?"), t.tx("A lista e a linha do tempo começam de novo.", "The list and the timeline start over."), t.tx("Apagar", "Delete")),
            Ask::Forget => ("net-forget", t.tx("Apagar os testes anteriores?", "Delete the previous tests?"), t.tx("Só a lista de resultados é apagada.", "Only the list of results is deleted."), t.tx("Apagar", "Delete")),
        };
        let Some(go) = ui::confirm(ctx, t, id, title, text, yes) else { return };
        self.ask = None;
        match ask {
            _ if !go => {}
            Ask::Renew => self.run(ctx, "renew", net::renew_ip),
            Ask::Reset => self.run(ctx, "reset", net::reset_stack),
            Ask::ForgetDrops => self.drops.forget(),
            Ask::Forget => {
                (self.past, self.speed) = (Some(vec![]), None);
                net::save_ran(&vec![]);
            }
        }
    }
}

const COMMON: &str = "21, 22, 80, 443, 3306, 8080";

fn when(t: &I18n, at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0).map_or("--".into(), |d| d.with_timezone(&chrono::Local).format(t.tx("%d/%m/%Y %H:%M", "%Y-%m-%d %H:%M")).to_string())
}

/// The path as a line with a stop for each router: where it goes, how long it takes, and where the time grows.
fn way_of(ui: &mut Ui, t: &I18n, hops: &[Hop], host: &str, running: bool, cut: bool) {
    let best = |h: &Hop| h.ms.iter().flatten().copied().reduce(f64::min);
    let top = hops.iter().filter_map(best).fold(1.0, f64::max);
    let slow = net::slowest(hops);
    let arrived = hops.last().filter(|h| h.last);
    ui::card(ui, |ui| {
        let end = arrived.and_then(best).map(|v| format!("  ·  {}", ms(t, v))).unwrap_or_default();
        ui::section(ui, &format!("{host}{end}"));
        ui.add_space(4.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        const TALL: f32 = 32.0;
        for (n, h) in hops.iter().enumerate() {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), TALL), Sense::hover());
            let name = h.ip.map_or(t.t("netx.noReply").to_string(), |i| i.to_string());
            let times = h.ms.map(|m| m.map_or("*".into(), |v| t.num(v, 1))).join("  ");
            resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{} {name} {times}", h.n)));
            let p = ui.painter();
            let at = pos2(r.left() + 13.0, r.center().y);
            let (up, down) = (if n == 0 { at.y } else { r.top() }, if n + 1 == hops.len() && !running { at.y } else { r.bottom() });
            p.vline(at.x, up..=down, Stroke::new(2.0, P.line_strong));
            if h.last {
                ui::glyph_at(ui, "Globe", part::net(), Rect::from_center_size(at, Vec2::splat(26.0)), 0.0);
            } else if h.ip.is_some() {
                p.circle_filled(at, 5.0, P.sky);
            } else {
                p.circle(at, 4.0, P.card, Stroke::new(1.5, P.faint));
            }
            let write = |x: f32, s: &str, font: FontId, c: Color32, wide: f32| {
                let g = ui::text_in(ui, s, font, c, wide, 1);
                let used = g.size().x;
                p.galley(pos2(x, r.center().y - g.size().y / 2.0), g, c);
                used
            };
            write(r.left() + 36.0, &h.n.to_string(), theme::mono(11.5), P.muted, 24.0);
            let wide = (r.width() * 0.42).min(270.0);
            let color = if h.last { P.strong } else if h.ip.is_some() { P.text } else { P.muted };
            write(r.left() + 60.0, &name, if h.ip.is_some() { theme::mono(12.5) } else { FontId::proportional(12.5) }, color, wide - 64.0);
            if let Some(b) = best(h) {
                let more = slow.filter(|s| s.0 == n).map(|s| s.1);
                let tint = if more.is_some() { P.warn } else { P.sky };
                let track = Rect::from_min_max(pos2(r.left() + wide, at.y - 2.0), pos2(r.right() - 150.0, at.y + 2.0));
                if track.width() > 30.0 {
                    p.rect_filled(track.with_max_x(track.left() + (track.width() * (b / top) as f32).max(3.0)), 2.0, tint.gamma_multiply(0.85));
                }
                write(r.right() - 140.0, &ms(t, b), theme::mono(12.5), P.strong, 70.0);
                if let Some(m) = more {
                    let g = ui::text_in(ui, &format!("+{}", ms(t, m)), theme::medium(10.5), P.warn, 70.0, 1);
                    let b = Rect::from_min_size(pos2(r.right() - g.size().x - 12.0, at.y - g.size().y / 2.0 - 2.0), g.size() + vec2(12.0, 4.0));
                    p.rect_filled(b, 6.0, P.warn.gamma_multiply(0.13));
                    p.galley(b.min + vec2(6.0, 2.0), g, P.warn);
                }
                resp.on_hover_text(format!("{name}\n{times} ms"));
            }
        }
        if running {
            let (r, _) = ui.allocate_exact_size(vec2(26.0, TALL), Sense::hover());
            ui.put(r, |ui: &mut Ui| ui::spinner(ui));
        }
        ui.add_space(6.0);
        if let (Some((n, by)), false) = (slow, running) {
            ui::help(ui, &t.tx("O tempo aumenta mais no salto {n} (+{ms}). Antes dele a demora é do seu lado; depois, da rede do provedor ou da distância.", "The time grows most at hop {n} (+{ms}). Before it the delay is on your side; after it, in the provider's network or the distance.").replace("{n}", &hops[n].n.to_string()).replace("{ms}", &ms(t, by)));
        }
        if cut && arrived.is_none() {
            ui::help(ui, t.tx("Você parou antes de chegar ao destino.", "You stopped it before it got to the destination."));
        } else if !running && !hops.is_empty() && arrived.is_none() {
            ui::help(ui, t.tx("O destino não respondeu ao ping; o caminho até ele pode continuar.", "The destination did not answer the ping; the path may go on."));
        }
    });
}

/// The dial of the speed test. Every ten times faster is the same step, so 20 and 900 Mbps can both be read.
fn gauge(ui: &mut Ui, t: &I18n, value: Option<f64>, name: &str, tint: Color32, waiting: bool) {
    const SIDE: f32 = 176.0;
    let part = value.map(|v| ((1.0 + v).log10() / 3.4) as f32);
    let text = value.map_or(String::new(), |v| t.num(v, usize::from(v < 9.95)));
    let r = ui::ring(ui, SIDE, part, tint, name, &text).rect;
    let p = ui.painter();
    if value.is_some() {
        p.text(r.center() + vec2(0.0, 30.0), egui::Align2::CENTER_CENTER, "Mbps", FontId::proportional(12.5), P.soft);
        p.text(r.center() - vec2(0.0, 32.0), egui::Align2::CENTER_CENTER, name, FontId::proportional(12.0), tint);
    } else if waiting {
        ui.put(Rect::from_center_size(r.center(), Vec2::splat(18.0)), |ui: &mut Ui| ui::spinner(ui));
    } else {
        ui::icon_at(ui, "Gauge", r.center(), 58.0, P.muted);
    }
}

/// A DNS server, its addresses and how long it takes to answer. `time`: still being measured without one.
#[allow(clippy::too_many_arguments)]
fn server(ui: &mut Ui, t: &I18n, d: &net::Dns, time: Option<Option<f64>>, worst: f64, fastest: bool, used: bool, applying: bool) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 74.0), Sense::click());
    let enabled = ui.is_enabled();
    let said = match time {
        Some(Some(v)) => ms(t, v),
        Some(None) => t.t("netx.noReply").into(),
        None => String::new(),
    };
    let mark = if used { Some((t.tx("em uso", "in use"), P.ok)) } else if fastest { Some((t.tx("mais rápido", "fastest"), P.corona)) } else { None };
    resp.widget_info(|| WidgetInfo::selected(Role::Button, enabled, used, format!("{} {} {said} {}", t.t("netx.use"), d.name, mark.map_or("", |m| m.0))));
    if !ui.is_rect_visible(r) {
        return resp;
    }
    let hot = ui::surface(ui, r, &resp, P.rose, used);
    let p = ui.painter().clone();
    let name = ui::text_in(ui, d.name, theme::semibold(14.0), P.strong, r.width() - 130.0, 1);
    let x = r.left() + 14.0;
    let mut after = x + name.size().x + 8.0;
    p.galley(pos2(x, r.top() + 13.0), name, P.strong);
    if let Some((s, c)) = mark {
        let g = ui::text_in(ui, s, theme::medium(10.5), c, 90.0, 1);
        let at = Rect::from_min_size(pos2(after, r.top() + 13.0), g.size() + vec2(12.0, 4.0));
        p.rect_filled(at, 6.0, c.gamma_multiply(0.13));
        p.galley(at.min + vec2(6.0, 2.0), g, c);
        after = at.right();
    }
    let quiet = ui::quiet(hot);
    let g = ui::text_in(ui, &d.ip.join("  "), theme::mono(11.5), quiet, r.width() - 28.0, 1);
    p.galley(pos2(x, r.top() + 36.0), g, quiet);
    if applying {
        ui.put(Rect::from_center_size(pos2(r.right() - 24.0, r.top() + 22.0), Vec2::splat(18.0)), |ui: &mut Ui| ui::spinner(ui));
    } else if time.is_none() {
        let at = Rect::from_min_size(pos2(r.right() - 66.0, r.top() + 16.0), vec2(52.0, 12.0));
        ui.put(at, |ui: &mut Ui| ui::skeleton(ui, at.size()));
    } else {
        let g = ui::text_in(ui, &said, theme::mono(14.0), if time.flatten().is_some() { P.strong } else { P.muted }, r.right() - after - 20.0, 1);
        p.galley(pos2(r.right() - 14.0 - g.size().x, r.top() + 13.0), g, P.strong);
    }
    let track = Rect::from_min_max(pos2(x, r.bottom() - 12.0), pos2(r.right() - 14.0, r.bottom() - 9.0));
    p.rect_filled(track, 2.0, P.line);
    if let Some(v) = time.flatten() {
        let part = ui::calm(ui, resp.id.with("level"), (v / worst).clamp(0.02, 1.0) as f32);
        p.rect_filled(track.with_max_x(track.left() + track.width() * part), 2.0, if fastest { P.corona } else { P.rose });
    }
    resp
}

/// One port and what it said.
fn door(ui: &mut Ui, t: &I18n, (port, state): (u16, Port)) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    let (said, c) = match state {
        Port::Open => (t.tx("Aberta", "Open"), P.ok),
        Port::Closed => (t.tx("Fechada", "Closed"), P.muted),
        Port::Silent => (t.tx("Sem resposta", "No answer"), P.warn),
    };
    let name = net::service(port);
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{port} {name} {said}")));
    let p = ui.painter();
    let open = state == Port::Open;
    p.add(ui::plate(r, if open { P.raised } else { P.card }, if open { P.ok.gamma_multiply(0.5) } else { P.line }));
    p.circle_filled(pos2(r.left() + 17.0, r.center().y), 4.0, c);
    let g = ui::text_in(ui, &port.to_string(), theme::mono(14.0), if open { P.strong } else { P.soft }, 60.0, 1);
    let x = r.left() + 30.0 + g.size().x + 9.0;
    p.galley(pos2(r.left() + 30.0, r.center().y - g.size().y / 2.0), g, P.strong);
    let g = ui::text_in(ui, if name.is_empty() { said } else { name }, FontId::proportional(12.0), P.muted, r.right() - x - 10.0, 1);
    p.galley(pos2(x, r.center().y - g.size().y / 2.0), g, P.muted);
    resp.on_hover_text(match state {
        Port::Open => t.tx("Aberta: um programa responde nela", "Open: a program answers on it"),
        Port::Closed => t.tx("Fechada: a máquina respondeu que não há nada nela", "Closed: the machine answered that nothing is there"),
        Port::Silent => t.tx("Sem resposta: um firewall costuma filtrar assim", "No answer: a firewall usually filters like this"),
    });
}

/// The addresses that people use: every IPv4 and one IPv6, which Windows makes by the dozen.
fn short(t: &I18n, ips: &[String]) -> String {
    let (six, four): (Vec<_>, Vec<_>) = ips.iter().partition(|i| i.contains(':'));
    let more = (six.len() > 1).then(|| t.tx("e mais {n} IPv6", "and {n} more IPv6").replace("{n}", &(six.len() - 1).to_string()));
    let six = six.iter().find(|i| !i.starts_with("fe80")).or(six.first());
    four.into_iter().chain(six.copied()).cloned().chain(more).collect::<Vec<_>>().join("\n")
}

/// A network card with everything Windows knows about it.
fn adapter(ui: &mut Ui, t: &I18n, a: &Adapter) {
    let mut cells: Vec<(&str, String)> = vec![(t.tx("Endereços", "Addresses"), short(t, &a.ips))];
    if a.up {
        cells.extend([
            (t.tx("Roteador", "Router"), short(t, &a.gateways)),
            ("DNS", a.dns.join("\n")),
            (t.tx("Velocidade do link", "Link speed"), if a.mbps > 0.0 { mbps(t, a.mbps) } else { String::new() }),
            (t.tx("Endereço automático (DHCP)", "Automatic address (DHCP)"), t.t(if a.dhcp { "netx.on" } else { "netx.off" }).into()),
            ("MTU", if a.mtu > 0 { a.mtu.to_string() } else { String::new() }),
        ]);
    }
    cells.push(("MAC", a.mac.clone()));
    if let Some(s) = &a.signal {
        cells.push((t.tx("Rede Wi-Fi", "Wi-Fi network"), if s.ssid.is_empty() { t.tx("O nome só aparece com a localização do Windows ligada", "The name only shows with the location of Windows on").into() } else { s.ssid.clone() }));
        cells.push((t.tx("Padrão", "Standard"), format!("{}{}", s.kind, s.channel.map(|c| format!("  ·  {} {c}", t.tx("canal", "channel"))).unwrap_or_default())));
        cells.push((t.tx("Recebe / envia", "Receives / sends"), format!("{} / {} Mbps", t.num(s.rx, 0), t.num(s.tx, 0))));
    }
    cells.retain(|c| !c.1.is_empty());
    ui::card(ui, |ui| {
        ui.horizontal(|ui| {
            ui::at_right(ui, |ui| if let Some(s) = &a.signal {
                let v = s.percent;
                ui::ring(ui, 52.0, Some(v as f32 / 100.0), if v >= 60 { P.ok } else if v >= 35 { P.warn } else { P.bad }, t.tx("Sinal", "Signal"), &format!("{v}"));
            });
            ui::glyph(ui, if a.wifi { "Wifi" } else { "Network" }, if a.up { P.rose } else { P.faint }, 46.0);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&a.name).font(theme::semibold(15.0)).color(P.strong));
                    if a.main {
                        ui::badge(ui, t.tx("leva a internet", "carries the internet"), P.ok);
                    }
                });
                ui.label(RichText::new(&a.description).size(12.0).color(P.muted));
            });
        });
        ui.add_space(8.0);
        ui::grid(ui, 214.0, cells.len(), |ui, n| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(RichText::new(cells[n].0).size(11.5).color(P.muted));
            let r = ui.add(egui::Label::new(RichText::new(&cells[n].1).font(theme::mono(12.5)).color(P.text)).wrap());
            if n == 0 && a.ips.len() > 2 {
                r.on_hover_text(a.ips.join("\n"));
            }
        });
    });
}

impl dh_core::Page for Tools {
    fn start(&mut self, _: &egui::Context) {
        self.drops.open();
    }
    fn background(&self, t: &I18n) -> Option<dh_core::Background> {
        Some(dh_core::Background { on: self.drops.on(), line: t.tx("Anota quando a internet cai e se foi na sua casa ou no provedor.", "Writes down when the internet drops and whether it was in your home or at the provider.").into() })
    }
    fn set_background(&mut self, on: bool, _: &egui::Context) {
        self.drops.set(on);
    }
    fn choose(&mut self, on: bool, _: &I18n, _: &egui::Context) -> bool {
        // `background` says off while the file is read, and `set` would lose the choice
        if !self.drops.read() {
            return false;
        }
        self.drops.set(on);
        true
    }
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        let d = self.drops.clone();
        Some(Box::new(move || d.keep()))
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        self.poll(ui.ctx());
        self.live.go_on(ui.ctx());
        self.open(ui.ctx(), self.tab);
        ui::head(ui, t, |ui| match self.tab {
            Tab::Live => {
                let (icon, text) = if self.live.paused.is_some() { ("Play", t.tx("Continuar", "Resume")) } else { ("Pause", t.tx("Pausar", "Pause")) };
                if ui::act(ui, icon, text, true).clicked() {
                    self.live.work.stop();
                    self.live.paused = if self.live.paused.is_some() { None } else { Some(self.live.now()) };
                }
            }
            Tab::Adapters if ui::again(ui, t, self.adapters_job.running()) => {
                self.msg = None;
                self.adapters_job.start(ui.ctx(), net::adapters);
            }
            Tab::Tweaks if ui::again(ui, t, self.state_job.running()) => {
                self.msg = None;
                self.read_state(ui.ctx());
            }
            _ => {}
        });
        let mut tab = self.tab;
        ui::side(ui, &mut tab, &[
            (Tab::Live, "Activity", "Ping"),
            (Tab::Drops, "History", t.tx("Quedas", "Drops")),
            (Tab::Speed, "Gauge", t.tx("Velocidade", "Speed")),
            (Tab::Dns, "Globe", "DNS"),
            (Tab::Route, "Route", t.tx("Rota", "Route")),
            (Tab::Ports, "Plug", t.tx("Portas", "Ports")),
            (Tab::Adapters, "Wrench", t.tx("Adaptadores", "Adapters")),
            (Tab::Tweaks, "SlidersHorizontal", t.tx("Ajustes", "Tweaks")),
        ], |ui, tab| {
            // a part that could not be read shows its own error, with a way to try again
            let own = tab == Tab::Adapters && self.adapters.is_none() || tab == Tab::Tweaks && self.state.is_none();
            if let Some(m) = self.msg.as_ref().filter(|_| !own) {
                let (c, s) = m.as_ref().map_or_else(|e| (P.bad, e), |s| (P.ok, s));
                ui::notice(ui, c, s.of(t));
            }
            match tab {
                Tab::Live => self.live.show(ui, cx),
                Tab::Drops => if self.drops.show(ui, t) {
                    self.ask = Some(Ask::ForgetDrops);
                },
                Tab::Route => self.route(ui, t),
                Tab::Speed => self.speed(ui, t),
                Tab::Dns => self.dns(ui, t),
                Tab::Ports => self.doors(ui, t),
                Tab::Adapters => self.adapters(ui, t),
                Tab::Tweaks => self.tweaks(ui, t),
            }
        });
        if tab != self.tab {
            self.tab = tab;
            if !self.act.running() {
                self.msg = None;
            }
        }
        self.questions(ui.ctx(), t);
    }
    fn hidden(&mut self, _cx: &mut Cx) {
        self.live.work.stop();
        self.live.wrong = None;
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        if self.test.running() || self.load.running() {
            return Some((t.tx("Medindo", "Measuring").into(), P.corona));
        }
        self.drops.out().then(|| (t.tx("Sem internet", "No internet").into(), P.bad))
    }
    fn open_tab(&mut self, tab: &str) {
        self.tab = match tab {
            "drops" => Tab::Drops,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_nobody_looked_is_a_gap_and_not_a_loss() {
        let l = [(1.0, Some(9.0)), (2.0, None), (3.0, Some(8.0)), (9.0, Some(7.0)), (10.0, Some(7.0))];
        assert_eq!(rests(&l), [l[0], l[1], l[2], (3.001, None), l[3], l[4]]);
        assert_eq!(marks(&l, 5.0).iter().filter(|m| m.1 == Some(5.0)).count(), 1);
    }

    #[test]
    fn both_loops_rest_together() {
        let n = AtomicU64::new(0);
        let looked = both(|| n.fetch_add(1, Relaxed) != 1);
        assert_eq!([looked(), looked(), looked()], [true, false, false], "the window was back before the other one asked");
    }

    /// Minimized or behind a game the page is not drawn: the questions end by themselves, before the next one.
    #[test]
    fn it_stops_asking_when_nobody_looks() {
        let (birth, seen) = (Instant::now() - Duration::from_secs(60), AtomicU64::new(58_500));
        assert!(looked(&seen, birth));
        seen.store(57_000, Relaxed);
        assert!(!looked(&seen, birth));
        let mut s = Stream::default();
        s.start(&egui::Context::default(), move |out| watch(out, "127.0.0.1", false, &|| looked(&seen, birth)));
        let t = Instant::now();
        while s.running() && t.elapsed() < Duration::from_secs(5) {
            assert!(s.poll().is_empty(), "nothing was asked");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!s.running());
    }

    #[test]
    fn a_choice_made_before_the_file_was_read_is_kept() {
        use dh_core::Page as _;
        assert!(dh_core::settings::testing());
        let file = dh_core::settings::data_dir().join("network-drops.json");
        let _ = std::fs::remove_file(&file);
        let (ctx, t) = (egui::Context::default(), I18n::new(dh_core::i18n::Lang::En));
        let mut p = Tools::default();
        assert!(!p.choose(true, &t, &ctx) && !p.background(&t).unwrap().on);
        p.start(&ctx);
        assert!((0..2000).any(|_| p.choose(true, &t, &ctx) || { std::thread::sleep(Duration::from_millis(5)); false }));
        dh_core::settings::flush();
        assert!(p.background(&t).unwrap().on && std::fs::read_to_string(&file).unwrap().contains(r#""on": true"#));
        std::fs::remove_file(file).unwrap();
    }
}
