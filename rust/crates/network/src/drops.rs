//! "Did the internet go down?": while the person leaves it on, writes down when nothing outside answered, for how long, and on
//! which side of the router the fault was.
use crate::networktools::lasts;
use crate::{lock, net};
use chrono::{Days, Local, NaiveDate, NaiveTime, TimeZone};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P, part};
use dh_core::{proc, settings, ui};
use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Role, Sense, Ui, Vec2, WidgetInfo, pos2, vec2};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const FILE: &str = "network-drops";
const KEEP_DAYS: i64 = 30;
/// Longest silence between two looks of a PC that is awake, in seconds.
const GAP: i64 = 40;
/// After it starts or wakes up, Windows takes a while to connect: that is not a drop.
const GRACE: i64 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cause {
    /// No network at all: the cable, the Wi-Fi, or the router is off.
    Pc,
    /// There is a network, but the router stopped answering.
    Home,
    /// The router answers and nothing after it does.
    Provider,
    /// The router never answers a ping, or there is none (a VPN).
    #[serde(other)]
    Unknown,
}
const CAUSES: [Cause; 4] = [Cause::Pc, Cause::Home, Cause::Provider, Cause::Unknown];
impl Cause {
    fn tint(self) -> Color32 {
        match self {
            Cause::Pc => P.violet,
            Cause::Home => P.warn,
            Cause::Provider => P.bad,
            Cause::Unknown => P.soft,
        }
    }
    fn name(self, t: &I18n) -> &'static str {
        match self {
            Cause::Pc => t.tx("PC sem rede", "PC with no network"),
            Cause::Home => t.tx("Roteador", "Router"),
            Cause::Provider => t.tx("Provedor", "Provider"),
            Cause::Unknown => t.tx("Sem como saber", "No way to know"),
        }
    }
    fn line(self, t: &I18n) -> &'static str {
        match self {
            Cause::Pc => t.tx("O PC ficou sem rede: cabo solto, Wi-Fi sem sinal ou roteador desligado.", "The PC had no network: a loose cable, no Wi-Fi signal or the router was off."),
            Cause::Home => t.tx("O roteador parou de responder: Wi-Fi fraco, cabo ou o próprio roteador.", "The router stopped answering: weak Wi-Fi, the cable or the router itself."),
            Cause::Provider => t.tx("O roteador respondia e nada depois dele: modem ou provedor.", "The router answered and nothing after it did: the modem or the provider."),
            Cause::Unknown => t.tx("O roteador não responde a ping, então não dá para saber de que lado foi.", "The router does not answer a ping, so there is no telling which side it was."),
        }
    }
}

/// Seconds since 1970.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Drop {
    from: i64,
    to: i64,
    cause: Cause,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Log {
    on: bool,
    /// When it was watching, the oldest first: with nothing written outside of them, nothing is known.
    spans: Vec<(i64, i64)>,
    drops: Vec<Drop>,
}
/// What one look at the network found.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Look {
    Fine,
    Out(Cause),
    /// Nothing answers, and Windows says that there is internet: this network does not let the test out.
    Blind,
}
/// What the looks have in common, since it started to watch or the PC woke up.
#[derive(Default)]
struct Eye {
    begun: Option<i64>,
    seen: i64,
    /// Something answered at least once.
    good: bool,
    /// First look without an answer.
    bad: Option<i64>,
    votes: [u32; 4],
    out: bool,
}

impl Log {
    /// Takes in one look. True: there is something new to keep.
    fn take(&mut self, e: &mut Eye, now: i64, look: Look) -> bool {
        // the PC slept, or its clock was changed: what was going on ended when it was last seen
        if e.begun.is_none() || now < e.seen || now - e.seen > GAP {
            *e = Eye { begun: Some(now), ..Default::default() };
            self.spans.push((now, now));
        }
        e.seen = now;
        if let Some(s) = self.spans.last_mut() {
            s.1 = now;
        }
        let cause = match look {
            Look::Blind => return false,
            Look::Fine => {
                if let Some(d) = self.drops.last_mut().filter(|_| e.out) {
                    d.to = now;
                }
                let ended = e.out;
                (e.good, e.bad, e.votes, e.out) = (true, None, [0; 4], false);
                return ended;
            }
            Look::Out(c) => c,
        };
        let from = *e.bad.get_or_insert(now);
        e.votes[cause as usize] += 1;
        // one look can be bad luck, two in a row are not
        if e.votes.iter().sum::<u32>() < 2 || !e.good && now - e.begun.unwrap_or(now) < GRACE {
            return false;
        }
        // a cable that is pulled looks for a moment like a silent router: what was seen the most counts
        let cause = CAUSES[(0..4).max_by_key(|n| (e.votes[*n], 4 - n)).unwrap_or(3)];
        if let Some(d) = self.drops.last_mut().filter(|_| e.out) {
            (d.to, d.cause) = (now, cause);
            return false;
        }
        e.out = true;
        self.drops.push(Drop { from, to: now, cause });
        true
    }
    fn tidy(&mut self, now: i64) {
        let old = now - KEEP_DAYS * 86400;
        self.spans.retain(|s| s.1 > old);
        self.drops.retain(|d| d.to > old);
        self.drops.drain(..self.drops.len().saturating_sub(2000));
    }
    /// The drops since `from`.
    fn since(&self, from: i64) -> &[Drop] {
        &self.drops[self.drops.partition_point(|d| d.to < from)..]
    }
    /// Seconds that it watched since `from`.
    fn watched(&self, from: i64) -> i64 {
        self.spans.iter().map(|s| (s.1 - s.0.max(from)).max(0)).sum()
    }
}

/// The router, and whether it is one that answers.
#[derive(Default)]
struct Gate {
    ip: Option<IpAddr>,
    talks: bool,
    looks: u32,
}
fn answers(ip: IpAddr, tcp: bool) -> bool {
    net::probe(ip, tcp).ok().flatten().is_some()
}
/// The last one is for a network that only has IPv6.
const FAR: [IpAddr; 3] = [IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)), IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)), IpAddr::V6(Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111))];
fn look(g: &mut Gate) -> Look {
    // the PC may have changed from cable to Wi-Fi
    if g.looks % 12 == 0 {
        let ip = net::main_adapter().ok().and_then(|a| a.gateways.iter().find_map(|x| x.parse::<Ipv4Addr>().ok())).map(IpAddr::V4);
        g.talks = ip.is_some_and(|i| answers(i, false) || ip == g.ip && g.talks);
        g.ip = ip;
    }
    g.looks += 1;
    if answers(FAR[0], false) {
        return Look::Fine;
    }
    // another server and another way of asking, all at once: one of them silent is not a drop
    let (any, router) = std::thread::scope(|s| {
        let far: Vec<_> = [(FAR[1], false), (FAR[0], true), (FAR[1], true), (FAR[2], false)].map(|(ip, tcp)| s.spawn(move || answers(ip, tcp))).into_iter().collect();
        let near = g.ip.map(|ip| s.spawn(move || answers(ip, false)));
        (far.into_iter().fold(false, |a, h| h.join().unwrap_or(false) || a), near.is_some_and(|h| h.join().unwrap_or(false)))
    });
    if any {
        Look::Fine
    } else if router {
        Look::Out(Cause::Provider)
    } else if net::main_adapter().is_err() {
        Look::Out(Cause::Pc)
    } else {
        Look::Out(if g.talks { Cause::Home } else { Cause::Unknown })
    }
}
/// Windows has its own test, through a web page, which also works where a ping does not.
fn windows_has_internet() -> bool {
    const ASK: &str = "$null=[Windows.Networking.Connectivity.NetworkInformation,Windows.Networking.Connectivity,ContentType=WindowsRuntime];$p=[Windows.Networking.Connectivity.NetworkInformation]::GetInternetConnectionProfile();if($p){[string]$p.GetNetworkConnectivityLevel()}";
    proc::ps(ASK, Duration::from_secs(20)).is_ok_and(|s| s.trim() == "InternetAccess")
}

#[derive(Default)]
struct Shared {
    log: Mutex<Log>,
    now: Mutex<Option<Look>>,
    /// Changes when the watch is turned on or off: the one of before sees it and ends.
    turn: AtomicU64,
    asked: AtomicBool,
    read: AtomicBool,
}
impl Shared {
    fn watch(&self, mine: u64) {
        dh_core::work::quiet();
        let (mut eye, mut gate, mut saved, mut blind) = (Eye::default(), Gate::default(), 0, (0, false));
        while self.turn.load(Relaxed) == mine {
            let mut l = look(&mut gate);
            let now = chrono::Utc::now().timestamp();
            if matches!(l, Look::Out(_)) && !eye.good {
                if now - blind.0 > 60 {
                    blind = (now, windows_has_internet());
                }
                if blind.1 {
                    l = Look::Blind;
                }
            }
            let now = chrono::Utc::now().timestamp();
            {
                let mut log = lock(&self.log);
                if self.turn.load(Relaxed) != mine {
                    return;
                }
                if log.take(&mut eye, now, l) || now - saved > 300 {
                    log.tidy(now);
                    settings::save_later(FILE, &*log);
                    saved = now;
                }
            }
            *lock(&self.now) = Some(l);
            std::thread::sleep(Duration::from_secs(if l == Look::Fine || l == Look::Blind { 5 } else { 1 }));
        }
    }
}

#[derive(Clone, Default)]
pub struct Drops(Arc<Shared>);
impl Drops {
    /// Reads what there is, once, and goes on watching if it was left on.
    pub fn open(&self) {
        if self.0.asked.swap(true, Relaxed) {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let log: Log = settings::load(FILE);
            let on = log.on;
            *lock(&me.0.log) = log;
            me.0.read.store(true, Relaxed);
            if on {
                me.0.watch(me.0.turn.load(Relaxed));
            }
        });
    }
    pub fn on(&self) -> bool {
        lock(&self.0.log).on
    }
    /// The file was read: before that `set` does nothing.
    pub fn read(&self) -> bool {
        self.0.read.load(Relaxed)
    }
    /// Nothing outside answers now.
    pub fn out(&self) -> bool {
        self.on() && matches!(*lock(&self.0.now), Some(Look::Out(_)))
    }
    pub fn set(&self, on: bool) {
        if !self.0.read.load(Relaxed) {
            return; // it would be written over what is still being read
        }
        let mine = {
            let mut l = lock(&self.0.log);
            if l.on == on {
                return;
            }
            l.on = on;
            settings::save_later(FILE, &*l);
            self.0.turn.fetch_add(1, Relaxed) + 1
        };
        *lock(&self.0.now) = None;
        // a test never asks the network
        if on && !cfg!(test) {
            let me = self.0.clone();
            std::thread::spawn(move || me.watch(mine));
        }
    }
    pub fn forget(&self) {
        let mut l = lock(&self.0.log);
        (l.spans, l.drops) = (vec![], vec![]);
        settings::save_later(FILE, &*l);
        drop(l);
        // a new watch, which starts to count from now
        if self.on() {
            self.set(false);
            self.set(true);
        }
    }
    /// The last minutes are not on the disk yet.
    pub fn keep(&self) {
        let l = lock(&self.0.log).clone();
        if l.on {
            _ = settings::save(FILE, &l);
        }
    }

    /// True: the person wants to erase it.
    pub fn show(&self, ui: &mut Ui, t: &I18n) -> bool {
        self.open();
        if !self.0.read.load(Relaxed) {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            ui::waiting(ui, t, None, 2, 90.0);
            return false;
        }
        let log = lock(&self.0.log).clone();
        let mut on = log.on;
        ui::card(ui, |ui| {
            let help = t.tx("Pergunta a um servidor da internet a cada 5 segundos, também com o DarkHub só perto do relógio. A lista fica neste PC por 30 dias.", "Asks a server on the internet every 5 seconds, also with DarkHub only near the clock. The list stays on this PC for 30 days.");
            let title = t.tx("Anotar as quedas da internet", "Write down internet drops");
            if ui::setting(ui, "History", title, help, |ui| ui::switch(ui, &mut on, title).changed()) {
                self.set(on);
            }
            if on {
                ui.ctx().request_repaint_after(Duration::from_secs(1));
                ui.add_space(6.0);
                let (color, text) = match *lock(&self.0.now) {
                    None => (P.soft, t.tx("Começando a olhar a conexão.", "Starting to look at the connection.")),
                    Some(Look::Fine) => (P.ok, t.tx("A internet está funcionando.", "The internet is working.")),
                    Some(Look::Out(c)) => (P.bad, c.line(t)),
                    Some(Look::Blind) => (P.warn, t.tx("Esta rede não deixa o teste passar, então as quedas dela não são anotadas.", "This network does not let the test out, so its drops are not written down.")),
                };
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 4.0, color);
                    ui.add(egui::Label::new(RichText::new(text).size(12.5).color(P.soft)).wrap());
                });
            }
        });
        if log.spans.is_empty() {
            if !on {
                ui::card(ui, |ui| ui::empty(ui, "History", t.tx("A internet caiu ou foi impressão?", "Did the internet go down, or did it only seem so?"), t.tx("Ligue acima e volte depois de algumas horas: cada queda aparece aqui com a hora, a duração e se foi na sua casa ou no provedor.", "Turn it on above and come back in a few hours: each drop shows up here with its time, how long it took and whether it was in your home or at the provider."), |_| {}));
            }
            return false;
        }
        let days = days(Local::now().date_naive());
        let week = days[days.len() - 1].1;
        let mut clear = false;
        numbers(ui, t, &log, week);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui::at_right(ui, |ui| {
                clear = ui::act(ui, "Trash2", t.tx("Limpar", "Clear"), true).clicked();
                if !log.drops.is_empty() && ui::act(ui, "Copy", t.tx("Copiar a lista", "Copy the list"), true).on_hover_text(t.tx("Para mandar ao provedor", "To send to the provider")).clicked() {
                    ui.copy_text(report(t, &log));
                }
            });
            ui::section(ui, t.tx("Últimos 7 dias", "Last 7 days"));
        });
        timeline(ui, t, &log, &days);
        let l = log.since(week);
        if !l.is_empty() {
            ui::section(ui, t.tx("Quedas", "Drops"));
            list(ui, t, l);
        }
        clear
    }
}

fn date(t: &I18n, d: NaiveDate) -> String {
    d.format(t.tx("%d/%m", "%m-%d")).to_string()
}
fn at(s: i64) -> chrono::DateTime<Local> {
    Local.timestamp_opt(s, 0).single().unwrap_or_default()
}
/// Today and the six days before it, with where each begins and ends.
fn days(today: NaiveDate) -> Vec<(NaiveDate, i64, i64)> {
    // on the night when the clocks change there may be no midnight
    let begins = |d: NaiveDate| (0..3).find_map(|h| Local.from_local_datetime(&d.and_time(NaiveTime::from_hms_opt(h, 0, 0)?)).earliest()).map_or(0, |x| x.timestamp());
    (0..7).filter_map(|n| today.checked_sub_days(Days::new(n))).map(|d| (d, begins(d), d.succ_opt().map_or(0, begins))).collect()
}
fn lost(l: &[Drop]) -> i64 {
    l.iter().map(|d| (d.to - d.from).max(1)).sum()
}
fn count(t: &I18n, n: usize) -> String {
    match n {
        0 => t.tx("nenhuma queda", "no drops").into(),
        1 => t.tx("1 queda", "1 drop").into(),
        n => t.tx("{n} quedas", "{n} drops").replace("{n}", &n.to_string()),
    }
}

fn numbers(ui: &mut Ui, t: &I18n, log: &Log, from: i64) {
    let l = log.since(from);
    let long = l.iter().map(|d| d.to - d.from).max();
    let most = CAUSES.into_iter().map(|c| (c, l.iter().filter(|d| d.cause == c).count())).max_by_key(|x| x.1).filter(|x| x.1 > 0);
    let tint = if l.is_empty() { P.ok } else { P.bad };
    let some = |s: i64| lasts(t, s as f64);
    let cells = [
        ("History", tint, t.tx("Quedas", "Drops"), l.len().to_string(), t.tx("em 7 dias", "in 7 days").to_string()),
        ("Clock", tint, t.tx("Sem internet", "Without internet"), if l.is_empty() { "0 s".into() } else { some(lost(l)) }, long.map_or(String::new(), |s| format!("{} {}", t.tx("a maior:", "the longest:"), some(s.max(1))))),
        ("Target", most.map_or(P.soft, |m| m.0.tint()), t.tx("Quase sempre", "Mostly"), most.map_or("--".into(), |m| m.0.name(t).to_string()), most.map_or(String::new(), |m| format!("{} {} {}", m.1, t.tx("de", "of"), l.len()))),
        ("Eye", part::net(), t.tx("Tempo anotado", "Time watched"), some(log.watched(from)), t.tx("com o DarkHub aberto", "with DarkHub open").into()),
    ];
    ui::grid(ui, 170.0, cells.len(), |ui, n| {
        let (icon, tint, label, value, detail) = &cells[n];
        ui::metric(ui, ui::Metric { icon, tint: *tint, label, value, detail, level: None, alarm: false, link: false });
    });
    if let Some((c, _)) = most {
        ui::help(ui, c.line(t));
    }
}

/// One line for each day, from midnight to midnight: what was watched, and the drops on it.
fn timeline(ui: &mut Ui, t: &I18n, log: &Log, days: &[(NaiveDate, i64, i64)]) {
    const NAME: f32 = 84.0;
    const TALL: f32 = 26.0;
    ui::card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (n, &(day, from, to)) in days.iter().enumerate() {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), TALL), Sense::hover());
            let l: Vec<&Drop> = log.since(from).iter().filter(|d| d.from < to).collect();
            let seen = log.spans.iter().any(|s| s.1 > from && s.0 < to);
            let name = match n {
                0 => t.tx("hoje", "today").to_string(),
                1 => t.tx("ontem", "yesterday").into(),
                _ => date(t, day),
            };
            resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{name}: {}", if seen { count(t, l.len()) } else { t.tx("nada anotado", "nothing written down").into() })));
            let p = ui.painter();
            let g = ui::text_in(ui, &name, FontId::proportional(12.5), if seen { P.text } else { P.faint }, NAME - 10.0, 1);
            p.galley(pos2(r.left(), r.center().y - g.size().y / 2.0), g, P.text);
            let track = Rect::from_min_max(pos2(r.left() + NAME, r.center().y), pos2(r.right() - 4.0, r.center().y));
            let x = |s: i64| track.left() + track.width() * ((s - from) as f64 / (to - from).max(1) as f64).clamp(0.0, 1.0) as f32;
            p.rect_filled(track.expand2(vec2(0.0, 1.0)), 1.0, P.line);
            for s in log.spans.iter().filter(|s| s.1 > from && s.0 < to) {
                p.rect_filled(Rect::from_x_y_ranges(x(s.0)..=x(s.1).max(x(s.0) + 1.5), track.top() - 4.0..=track.top() + 4.0), 2.0, part::net().gamma_multiply(0.45));
            }
            let mouse = resp.hover_pos();
            let mut near: Option<(f32, &Drop)> = None;
            for d in l {
                // a drop of a few seconds is less than a pixel of a day
                let (a, b) = (x(d.from), x(d.to).max(x(d.from) + 3.0));
                p.rect_filled(Rect::from_x_y_ranges(a..=b, track.top() - 9.0..=track.top() + 9.0), 1.5, d.cause.tint());
                if let Some(m) = mouse {
                    let far = if (a..=b).contains(&m.x) { 0.0 } else { (m.x - a).abs().min((m.x - b).abs()) };
                    if far < 6.0 && near.is_none_or(|n| far < n.0) {
                        near = Some((far, d));
                    }
                }
            }
            if let Some((_, d)) = near {
                resp.on_hover_text_at_pointer(format!("{}  ·  {}\n{}", at(d.from).format("%H:%M:%S"), lasts(t, (d.to - d.from) as f64), d.cause.line(t)));
            }
        }
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
        for h in 0..=4 {
            let x = egui::lerp(r.left() + NAME..=r.right() - 4.0, h as f32 / 4.0);
            let side = [Align2::LEFT_BOTTOM, Align2::CENTER_BOTTOM, Align2::RIGHT_BOTTOM][usize::from(h > 0) + usize::from(h == 4)];
            ui.painter().text(pos2(x, r.bottom()), side, format!("{}h", h * 6), theme::mono(10.5), P.muted);
        }
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            let mut mark = |c: Color32, s: &str| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, c);
                ui.label(RichText::new(s).size(12.0).color(P.soft));
                ui.add_space(8.0);
            };
            mark(part::net().gamma_multiply(0.45), t.tx("com internet", "with internet"));
            CAUSES.iter().filter(|c| log.drops.iter().any(|d| d.cause == **c)).for_each(|c| mark(c.tint(), c.name(t)));
        });
    });
}

fn list(ui: &mut Ui, t: &I18n, l: &[Drop]) {
    const MOST: usize = 40;
    ui::card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for d in l.iter().rev().take(MOST) {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
            let (when, long) = (at(d.from).format(t.tx("%d/%m  %H:%M:%S", "%m-%d  %H:%M:%S")).to_string(), lasts(t, (d.to - d.from) as f64));
            resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{when}, {long}, {}", d.cause.name(t))));
            let p = ui.painter();
            p.circle_filled(pos2(r.left() + 6.0, r.center().y), 4.0, d.cause.tint());
            for (x, s, font, c, wide) in [(20.0, when.as_str(), theme::mono(12.5), P.text, 130.0), (156.0, &long, theme::mono(12.5), P.strong, 80.0), (240.0, d.cause.line(t), FontId::proportional(12.5), P.soft, r.width() - 244.0)] {
                let g = ui::text_in(ui, s, font, c, wide, 1);
                p.galley(pos2(r.left() + x, r.center().y - g.size().y / 2.0), g, c);
            }
            resp.on_hover_text(d.cause.line(t));
        }
        if l.len() > MOST {
            ui::help(ui, &t.tx("E mais {n}. Copiar a lista leva todas.", "And {n} more. Copy the list takes them all.").replace("{n}", &(l.len() - MOST).to_string()));
        }
    });
}

/// The list as text, for a message to the provider.
fn report(t: &I18n, log: &Log) -> String {
    let mut s = format!("{}: {}, {}\n", t.tx("Quedas da internet", "Internet drops"), count(t, log.drops.len()), lasts(t, lost(&log.drops) as f64));
    for d in &log.drops {
        s += &format!("{}  {}  {}\n", at(d.from).format(t.tx("%d/%m/%Y %H:%M:%S", "%Y-%m-%d %H:%M:%S")), lasts(t, (d.to - d.from) as f64), d.cause.line(t));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;
    use Cause::*;
    use Look::*;

    /// One look a second from `from`, each repeated as many times as it says.
    fn play(log: &mut Log, e: &mut Eye, from: i64, looks: &[(Look, i64)]) -> i64 {
        let mut now = from;
        for (l, n) in looks {
            for _ in 0..*n {
                log.take(e, now, *l);
                now += 1;
            }
        }
        now
    }

    #[test]
    fn a_drop_has_its_time_and_its_side() {
        let (mut log, mut e) = (Log::default(), Eye::default());
        play(&mut log, &mut e, 1000, &[(Fine, 10), (Out(Provider), 60), (Fine, 5), (Out(Home), 1), (Fine, 5), (Out(Home), 2), (Out(Pc), 30), (Fine, 1)]);
        assert_eq!(log.drops, [Drop { from: 1010, to: 1070, cause: Provider }, Drop { from: 1081, to: 1113, cause: Pc }], "one lost look is not a drop, and a pulled cable is not the router");
        assert_eq!((log.spans.clone(), log.watched(0), log.watched(1100)), (vec![(1000, 1113)], 113, 13));
        assert_eq!((log.since(1075).len(), log.since(0).len(), log.since(2000).len()), (1, 2, 0));
    }
    #[test]
    fn sleep_start_and_blocked_networks_are_not_drops() {
        let (mut log, mut e) = (Log::default(), Eye::default());
        // the network comes up a few seconds after Windows
        let t = play(&mut log, &mut e, 0, &[(Out(Pc), 20), (Fine, 10)]);
        assert!(log.drops.is_empty());
        // the lid closes in the middle of a drop: it ends there, and the hours of sleep are not part of it
        let t = play(&mut log, &mut e, t, &[(Out(Provider), 10)]);
        play(&mut log, &mut e, t + 9000, &[(Out(Pc), 5), (Fine, 5)]);
        assert_eq!((log.drops.clone(), log.spans.len()), (vec![Drop { from: 30, to: 39, cause: Provider }], 2));
        // the clock of the PC went back
        play(&mut log, &mut e, 100, &[(Fine, 3)]);
        assert_eq!(log.spans.len(), 3);
        let (mut log, mut e) = (Log::default(), Eye::default());
        play(&mut log, &mut e, 0, &[(Blind, 500)]);
        assert!(log.drops.is_empty());
        // without internet since the start: after the grace it is one
        let (mut log, mut e) = (Log::default(), Eye::default());
        play(&mut log, &mut e, 0, &[(Out(Provider), 100)]);
        assert_eq!(log.drops, [Drop { from: 0, to: 99, cause: Provider }]);
    }
    #[test]
    fn it_does_not_grow_for_ever() {
        let mut log = Log { on: true, spans: vec![(0, 10), (100, 40 * 86400)], drops: (0..3000).map(|n| Drop { from: 39 * 86400 + n, to: 39 * 86400 + n, cause: Unknown }).collect() };
        log.drops.insert(0, Drop { from: 5, to: 6, cause: Pc });
        log.tidy(40 * 86400);
        assert_eq!((log.spans.len(), log.drops.len()), (1, 2000));
        // what a later version writes is still read
        let l: Log = serde_json::from_str(r#"{"on":true,"drops":[{"from":1,"to":2,"cause":"moon"}],"new":1}"#).unwrap();
        assert_eq!((l.on, l.drops[0].cause), (true, Unknown));
    }
    #[test]
    fn a_week_of_days() {
        let d = days(NaiveDate::from_ymd_opt(2026, 3, 2).unwrap());
        assert_eq!((d.len(), d[1].0.to_string()), (7, "2026-03-01".into()));
        assert!(d.windows(2).all(|w| w[0].1 == w[1].2) && d.iter().all(|x| (22..=26).contains(&((x.2 - x.1) / 3600))));
    }
    /// The page with a week of drops: every row has a name, and the list for the provider has them all.
    #[test]
    fn the_week_on_screen() {
        use egui_kittest::{Harness, kittest::Queryable};
        let t = I18n::new(Lang::Pt);
        let now = chrono::Utc::now().timestamp();
        let drops = Drops::default();
        drops.0.asked.store(true, Relaxed);
        drops.0.read.store(true, Relaxed);
        *lock(&drops.0.log) = Log { on: false, spans: vec![(now - 200_000, now)], drops: vec![Drop { from: now - 90_000, to: now - 89_000, cause: Home }, Drop { from: now - 50, to: now - 20, cause: Provider }] };
        let text = report(&t, &lock(&drops.0.log));
        assert!(text.starts_with("Quedas da internet: 2 quedas, 17 min\n") && text.lines().count() == 3, "{text}");
        let d = drops.clone();
        let mut ready = false;
        let mut h = Harness::builder().with_size(vec2(900.0, 900.0)).build_ui(move |ui| {
            if std::mem::replace(&mut ready, true) {
                d.show(ui, &t);
            } else {
                egui_extras::install_image_loaders(ui.ctx());
                theme::install(ui.ctx()); // counts from the next frame
            }
        });
        h.run_steps(4);
        h.get_by_label_contains("hoje: ");
        h.get_by_label_contains(", 30 s, Provedor");
        assert!(h.query_all_by_label("Anotar as quedas da internet").count() > 0);
    }
}
