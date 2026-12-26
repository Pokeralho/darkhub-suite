//! Security: the four layers that DarkHub adds to Windows, each one with what it really does now, and the tools to check
//! programs, links and connections. `hub` is the first view, `parts` what opens from it.
mod dns;
mod hub;
pub(crate) mod look;
mod parts;

pub use dns::dns_use;

use crate::feeds::{self, IpLists, SOURCES};
use crate::hardening::{self, Look};
use crate::links::Verdict;
use crate::realtime::{self, ENGINE, Guard};
use crate::{Live, Msg, Task, hosts, net, procscan};
use dh_core::i18n::I18n;
use dh_core::theme::P;
use dh_core::ui::{self, Job};
use dh_core::{Cx, activity, settings, sys};
use dns::DNS;
use eframe::egui::{self, Color32, Ui};
use look::Known;
use serde::Deserialize;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum View {
    #[default]
    Hub,
    Sites,
    Attacks,
    Files,
    Windows,
    Programs,
    Links,
    Network,
    Trackers,
    Rules,
}

/// Blocked by "block trackers". facebook.com itself stays out: blocking it takes the whole site down.
const TRACKERS: [&str; 21] = [
    "doubleclick.net", "google-analytics.com", "analytics.google.com", "googletagmanager.com", "connect.facebook.net", "ads.twitter.com", "scorecardresearch.com", "quantserve.com", "adnxs.com", "mathtag.com", "bluekai.com", "krxd.net",
    "demdex.net", "omtrdc.net", "everesttech.net", "pixel.rubiconproject.com", "pubmatic.com", "openx.net", "adroll.com", "taboola.com", "outbrain.com",
];

pub fn custom_trackers() -> Vec<String> {
    if settings::data_dir().join("security-trackers.json").is_file() {
        return settings::load("security-trackers");
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Old {
        custom: Vec<String>,
    }
    let old: Old = std::fs::read(settings::electron_dir().join("tracking.domains.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    domains(&old.custom.join("\n")).0
}

/// One per line: (usable, not usable).
fn domains(text: &str) -> (Vec<String>, Vec<String>) {
    let (mut ok, mut bad) = (vec![], vec![]);
    for l in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        match feeds::domain(l) {
            Some(d) if !ok.contains(&d) && ok.len() < 500 => ok.push(d),
            Some(_) => {}
            None => bad.push(l.to_string()),
        }
    }
    (ok, bad)
}

pub fn all_trackers(own: &[String]) -> Vec<String> {
    let mut l: Vec<String> = TRACKERS.iter().map(|s| s.to_string()).collect();
    // the hosts file only blocks exact names
    l.extend(["www.google-analytics.com", "ssl.google-analytics.com", "www.googletagmanager.com", "ad.doubleclick.net", "stats.g.doubleclick.net", "ib.adnxs.com", "cdn.taboola.com", "widgets.outbrain.com"].map(String::from));
    l.extend(own.iter().cloned());
    l.sort();
    l.dedup();
    l
}

/// How many of these names the hosts file blocks now.
fn blocked(text: &str, names: &[String]) -> usize {
    let set: std::collections::HashSet<String> = hosts::entries(text).filter(|(ip, _)| ["0.0.0.0", "127.0.0.1", "::", "::1"].contains(ip)).flat_map(|e| e.1).map(str::to_lowercase).collect();
    names.iter().filter(|n| set.contains(*n)).count()
}

// ---------- what is on now

/// What DarkHub has in the hosts file.
#[derive(Clone, Default, Debug)]
struct InHosts {
    /// Names of the community block, when there is one.
    community: Option<usize>,
    trackers: bool,
    /// Known trackers that are blocked, whoever did it.
    blocked: usize,
    old_shield: bool,
}

/// Everything that is read in a moment, without PowerShell.
#[derive(Clone, Debug)]
struct Seen {
    cards: Result<Vec<dns::Card>, String>,
    /// There is a DNS from before to go back to.
    dns_kept: bool,
    hosts: Result<InHosts, String>,
    /// Our rules, and whether the firewall works at all.
    fire: Result<(feeds::Barred, Option<bool>), String>,
    lists: feeds::State,
    rules: feeds::Rules,
    own: Vec<String>,
    /// Bad files that real time can recognise.
    known: usize,
    guard: Guard,
    folders: usize,
    /// The service of Microsoft Defender runs.
    defender: Option<bool>,
}

fn look_at() -> Seen {
    let own = custom_trackers();
    let hosts = hosts::read().map(|h| InHosts { community: hosts::community_count(&h.text).filter(|n| *n > 0), trackers: hosts::tracking(&h), blocked: blocked(&h.text, &all_trackers(&own)), old_shield: hosts::has(&h.text, hosts::OLD_SHIELD) });
    let known = feeds::known();
    let p = ENGINE.config().protection;
    Seen {
        cards: dns::cards(),
        dns_kept: dns::kept(),
        hosts,
        fire: feeds::barred().map(|b| (b, feeds::firewall_works())),
        lists: feeds::state(),
        rules: feeds::rules(),
        own,
        known,
        guard: realtime::guard(&p, known, realtime::clam_ready(&p)),
        folders: p.folders.len(),
        defender: realtime::defender(),
    }
}

// ---------- the four layers

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Layer {
    Sites,
    Attacks,
    Files,
    Windows,
}
impl Layer {
    const ALL: [Self; 4] = [Self::Sites, Self::Attacks, Self::Files, Self::Windows];
    fn icon(self) -> &'static str {
        match self {
            Self::Sites => "Globe",
            Self::Attacks => "Ban",
            Self::Files => "FileSearch",
            Self::Windows => "Lock",
        }
    }
    fn tint(self) -> Color32 {
        match self {
            Self::Sites => P.sky,
            Self::Attacks => P.peach,
            Self::Files => P.violet,
            Self::Windows => P.teal,
        }
    }
    fn name(self, t: &I18n) -> &'static str {
        match self {
            Self::Sites => t.tx("Sites perigosos", "Dangerous sites"),
            Self::Attacks => t.tx("Endereços de ataque", "Attack addresses"),
            Self::Files => t.tx("Arquivos perigosos", "Dangerous files"),
            Self::Windows => t.tx("Blindagem do Windows", "Windows hardening"),
        }
    }
    fn view(self) -> View {
        match self {
            Self::Sites => View::Sites,
            Self::Attacks => View::Attacks,
            Self::Files => View::Files,
            Self::Windows => View::Windows,
        }
    }
}

/// How much of a layer works. Only `On` counts, and only it is green.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum How {
    Reading,
    /// Windows did not answer.
    Unknown,
    Off,
    Partial,
    On,
}

/// A layer in words: one for the state, one line for what it does now.
#[derive(Clone, PartialEq, Debug)]
struct State {
    how: How,
    word: String,
    line: String,
}
impl State {
    fn new(how: How, word: &str, line: impl Into<String>) -> Self {
        Self { how, word: word.into(), line: line.into() }
    }
    fn color(&self) -> Color32 {
        match self.how {
            How::On => P.ok,
            How::Partial | How::Unknown => P.warn,
            How::Reading | How::Off => P.muted,
        }
    }
}

fn no_answer(t: &I18n, e: &str) -> State {
    State::new(How::Unknown, t.tx("Sem resposta", "No answer"), why(t, e))
}

fn sites(t: &I18n, s: &Seen) -> State {
    let (on, off) = (t.tx("Ligada", "On"), t.tx("Desligada", "Off"));
    let cards = match &s.cards {
        Ok(c) => c.as_slice(),
        Err(e) => return no_answer(t, e),
    };
    let filters: Vec<usize> = cards.iter().filter_map(dns::Card::filter).collect();
    if !cards.is_empty() && filters.len() == cards.len() {
        let (name, _, _, what) = DNS[filters[0]];
        return State::new(How::On, on, if filters.iter().any(|f| *f != filters[0]) {
            t.tx("Todas as redes usam um DNS que recusa sites de vírus e golpes", "Every network uses a DNS that refuses sites with viruses and scams").to_string()
        } else {
            let what = match what {
                "secx.dns.ads" => t.tx("recusa anúncios, rastreadores e sites de vírus", "refuses ads, trackers and sites with viruses"),
                "secx.dns.family" => t.tx("recusa sites de vírus, golpes e conteúdo adulto", "refuses sites with viruses, scams and adult content"),
                _ => t.tx("recusa sites de vírus e golpes", "refuses sites with viruses and scams"),
            };
            format!("{} {name} {what}", t.tx("O DNS", "The DNS"))
        });
    }
    if let Some(n) = s.hosts.as_ref().ok().and_then(|h| h.community) {
        return State::new(How::On, on, t.tx("{n} sites da lista não abrem neste PC", "{n} sites of the list do not open on this PC").replace("{n}", &look::many(t, n)));
    }
    if !filters.is_empty() {
        let line = t.tx("Só {a} de {b} redes usam um DNS com filtro", "Only {a} of {b} networks use a DNS with a filter").replace("{a}", &filters.len().to_string()).replace("{b}", &cards.len().to_string());
        return State::new(How::Partial, t.tx("Parcial", "Partial"), line);
    }
    State::new(How::Off, off, if cards.is_empty() { t.tx("Nenhuma rede conectada agora", "No network connected now") } else { t.tx("O DNS de agora não é um dos que filtram", "The DNS in use is not one of those that filter") })
}

fn attacks(t: &I18n, s: &Seen) -> State {
    let (b, works) = match &s.fire {
        Ok(f) => f,
        Err(e) => return no_answer(t, e),
    };
    if b.rules == 0 {
        return State::new(How::Off, t.tx("Desligada", "Off"), t.tx("O Firewall não barra endereços conhecidos por ataques", "The Firewall does not bar addresses known for attacks"));
    }
    if *works == Some(false) {
        return State::new(How::Partial, t.tx("Sem efeito", "No effect"), t.tx("As regras existem, mas o Firewall do Windows está desligado", "The rules are there, but Windows Firewall is off"));
    }
    if b.on < b.rules {
        return State::new(How::Partial, t.tx("Parcial", "Partial"), t.tx("Só {a} de {b} regras do DarkHub estão ligadas", "Only {a} of {b} DarkHub rules are on").replace("{a}", &b.on.to_string()).replace("{b}", &b.rules.to_string()));
    }
    State::new(How::On, t.tx("Ligada", "On"), t.tx("O Firewall barra {n} endereços, na entrada e na saída", "The Firewall bars {n} addresses, coming in and going out").replace("{n}", &look::many(t, b.addresses)))
}

fn files(t: &I18n, s: &Seen) -> State {
    match s.guard {
        Guard::Off => State::new(How::Off, t.tx("Desligada", "Off"), t.tx("O DarkHub não confere os arquivos que chegam", "DarkHub does not check the files that arrive")),
        Guard::Blind => State::new(How::Partial, t.tx("Sem listas", "No lists"), t.tx("Ligada, mas sem nada para comparar: não reconhece vírus", "On, but with nothing to compare with: it recognises no virus")),
        Guard::Nowhere => State::new(How::Partial, t.tx("Sem pastas", "No folders"), t.tx("Ligada, mas sem nenhuma pasta para vigiar", "On, but with no folder to watch")),
        Guard::On => State::new(How::On, t.tx("Ligada", "On"), if s.folders == 1 { t.tx("Confere o que chega em 1 pasta, com o DarkHub aberto", "Checks what arrives in 1 folder, with DarkHub open").into() } else { t.tx("Confere o que chega em {n} pastas, com o DarkHub aberto", "Checks what arrives in {n} folders, with DarkHub open").replace("{n}", &s.folders.to_string()) }),
    }
}

fn windows(t: &I18n, l: Option<&Result<Look, String>>) -> State {
    let l = match l {
        None => return State::new(How::Reading, t.tx("Conferindo", "Checking"), t.tx("Lendo as proteções do Windows", "Reading the protections of Windows")),
        Some(Err(e)) => return no_answer(t, e),
        Some(Ok(l)) => l,
    };
    let (all, out) = (l.essentials().count(), l.missing());
    if out.is_empty() {
        return State::new(How::On, t.tx("Ligada", "On"), t.tx("As {n} proteções essenciais estão ligadas", "The {n} essential protections are on").replace("{n}", &all.to_string()));
    }
    let on = all - out.len();
    let word = format!("{on} {} {all}", t.tx("de", "of"));
    let names: Vec<String> = out.iter().take(2).map(|i| lower(parts::hard_words(t, i.id).0)).collect();
    let more = if out.len() > 2 { format!(" {} {}", t.tx("e mais", "and"), out.len() - 2) + t.tx("", " more") } else { String::new() };
    State::new(if on == 0 { How::Off } else { How::Partial }, &word, format!("{} {}{more}", if out.len() == 1 { t.tx("Falta:", "Missing:") } else { t.tx("Faltam:", "Missing:") }, names.join(", ")))
}

/// For the middle of a sentence; names that start with an acronym stay as they are.
fn lower(s: &str) -> String {
    let mut c = s.chars();
    match (c.next(), c.next()) {
        (Some(a), Some(b)) if b.is_lowercase() => a.to_lowercase().chain([b]).chain(c).collect(),
        _ => s.into(),
    }
}

/// Errors in words; the ones of this page first.
fn why(t: &I18n, e: &str) -> String {
    match e {
        "closed" => t.tx("O programa já tinha fechado.", "The program had already closed.").into(),
        "other-program" => t.tx("Este programa já fechou e outro usa o número dele agora. Confira de novo.", "This program has closed and another one uses its number now. Check again.").into(),
        "kill-denied" => t.tx("O Windows não deixou encerrar este programa: ele é protegido.", "Windows did not let this program be closed: it is protected.").into(),
        "dns-silent" => t.tx("Este DNS não respondeu a partir da sua rede, então nada mudou.", "This DNS did not answer from your network, so nothing was changed.").into(),
        "no-network" => t.tx("Nenhuma rede conectada agora.", "No network connected now.").into(),
        e => crate::explain(t, e),
    }
}

// ---------- changes

/// One thing that can be turned on from the first view.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Sites,
    Attacks,
    Files,
    Hard(&'static str),
}
impl Step {
    fn layer(self) -> Layer {
        match self {
            Self::Sites => Layer::Sites,
            Self::Attacks => Layer::Attacks,
            Self::Files => Layer::Files,
            Self::Hard(_) => Layer::Windows,
        }
    }
    /// What it is called in the question, and what it changes.
    fn words(self, t: &I18n) -> (&'static str, &'static str) {
        match self {
            Self::Sites => (t.tx("DNS Quad9 em todas as redes", "Quad9 DNS on every network"), t.tx("Recusa sites de vírus e golpes. O DNS de agora fica guardado.", "Refuses sites with viruses and scams. The DNS of now is kept.")),
            Self::Attacks => (t.tx("Barrar endereços de ataque", "Bar attack addresses"), t.tx("Baixa listas públicas e cria regras próprias no Firewall.", "Downloads public lists and creates its own Firewall rules.")),
            Self::Files => (t.tx("Conferir os arquivos que chegam", "Check the files that arrive"), t.tx("Baixa listas de vírus e vigia Downloads e Área de Trabalho.", "Downloads lists of viruses and watches Downloads and Desktop.")),
            Self::Hard(id) => parts::hard_words(t, id),
        }
    }
}

/// What is off and can be turned on here, in the order of the layers.
fn missing(s: &Seen, l: Option<&Result<Look, String>>, t: &I18n) -> Vec<Step> {
    let open = |s: State| matches!(s.how, How::Off | How::Partial);
    let mut v = vec![];
    if open(sites(t, s)) && s.cards.as_ref().is_ok_and(|c| !c.is_empty()) {
        v.push(Step::Sites);
    }
    // rules without effect: only the firewall itself can solve it
    if open(attacks(t, s)) && s.fire.as_ref().is_ok_and(|f| f.1 != Some(false)) {
        v.push(Step::Attacks);
    }
    if open(files(t, s)) {
        v.push(Step::Files);
    }
    if let Some(Ok(l)) = l {
        v.extend(l.missing().iter().map(|i| Step::Hard(i.id)));
    }
    v
}

/// What a change has to say, and how Windows is after it when that was read.
struct Done {
    good: bool,
    text: String,
    look: Option<Look>,
}
impl Done {
    fn said(text: impl Into<String>) -> Self {
        Self { good: true, text: text.into(), look: None }
    }
}

/// Downloads the lists that are missing or older than a day, and puts them in the firewall.
fn bar_attacks(t: &I18n, l: &Live, fresh: bool) -> Result<usize, String> {
    let st = feeds::state();
    let used: Vec<_> = SOURCES.iter().filter(|s| s.kind == "ip" && st.on(s)).collect();
    if used.is_empty() {
        // every list was turned off one by one
        feeds::edit(|s| for x in SOURCES.iter().filter(|x| x.kind == "ip" && x.default_enabled) {
            s.feeds.entry(x.id.clone()).or_default().enabled = Some(true);
        })?;
    }
    let old = |id: &str| st.feeds.get(id).is_none_or(|f| f.count == 0 || f.updated.is_none_or(|u| crate::now() - u > 86_400_000));
    if fresh || used.is_empty() || used.iter().any(|s| old(&s.id)) {
        l.line(t.tx("Baixando as listas de endereços", "Downloading the lists of addresses"));
        feeds::update_enabled(Some("ip")); // without internet the copies that are here still work
    }
    l.line(t.tx("Criando as regras no Firewall", "Creating the Firewall rules"));
    feeds::apply_firewall()
}

/// Turns one layer on or off.
fn turn(t: &I18n, which: Layer, on: bool, l: &Live) -> Result<Done, String> {
    match (which, on) {
        (Layer::Sites, true) => {
            l.line(t.tx("Trocando o DNS das redes conectadas", "Changing the DNS of the connected networks"));
            dns_use(Some(DNS[0].1)).map(|()| Done::said(t.tx("O DNS Quad9 está em uso. O de antes ficou guardado.", "The Quad9 DNS is in use. The one from before was kept.")))
        }
        (Layer::Sites, false) => {
            l.line(t.tx("Voltando ao que era antes", "Going back to how it was"));
            if hosts::read()?.text.contains(hosts::BEGIN) {
                feeds::remove_hosts()?;
            }
            if !dns::kept() {
                return Ok(Done::said(t.tx("As listas saíram do arquivo hosts. O DNS não mudou.", "The lists left the hosts file. The DNS did not change.")));
            }
            dns_use(None)?;
            Ok(Done::said(t.tx("Os sites voltam a abrir pelo DNS de antes.", "Sites open through the DNS from before again.")))
        }
        (Layer::Attacks, true) => bar_attacks(t, l, false).map(|n| Done::said(t.tx("O Firewall barra {n} endereços.", "The Firewall bars {n} addresses.").replace("{n}", &look::many(t, n)))),
        (Layer::Attacks, false) => {
            l.line(t.tx("Tirando as regras do DarkHub", "Taking the DarkHub rules out"));
            feeds::remove_firewall().map(|()| Done::said(t.tx("As regras do DarkHub saíram do Firewall. As suas não mudaram.", "The DarkHub rules left the Firewall. Yours did not change.")))
        }
        (Layer::Files, true) => {
            l.line(t.tx("Baixando as listas de arquivos perigosos", "Downloading the lists of dangerous files"));
            ENGINE.turn_on()?;
            Ok(Done::said(t.tx("O DarkHub confere os arquivos que chegam, enquanto estiver aberto.", "DarkHub checks the files that arrive, while it is open.")))
        }
        (Layer::Files, false) => {
            ENGINE.set(|c| c.protection.enabled = false);
            Ok(Done::said(t.tx("O DarkHub parou de conferir os arquivos que chegam.", "DarkHub stopped checking the files that arrive.")))
        }
        (Layer::Windows, _) => Err(String::new()), // item by item, on its own view
    }
}

/// Turns on all that was asked: each one by itself, so that what fails does not stop the others.
fn turn_on(t: &I18n, steps: &[Step], l: &Live) -> Done {
    let (mut good, mut bad, mut look) = (vec![], vec![], None);
    let mut note = |s: Step, r: Result<(), String>| match r {
        Ok(()) => good.push(s.words(t).0),
        Err(e) => bad.push(format!("{} ({})", s.words(t).0, why(t, &e).trim_end_matches('.'))),
    };
    // the DNS last: the downloads go through the one that works now
    for s in [Step::Attacks, Step::Files] {
        if steps.contains(&s) {
            note(s, turn(t, s.layer(), true, l).map(|_| ()));
        }
    }
    let ids: Vec<&'static str> = steps.iter().filter_map(|s| if let Step::Hard(id) = s { Some(*id) } else { None }).collect();
    if !ids.is_empty() {
        l.line(t.tx("Lendo as proteções do Windows", "Reading the protections of Windows"));
        match hardening::apply_all(&ids, |id| l.line(parts::hard_words(t, id).0)) {
            Ok((each, after)) => {
                each.into_iter().for_each(|(id, r)| note(Step::Hard(id), r));
                look = Some(Look::of(&after));
            }
            Err(e) => ids.iter().for_each(|id| note(Step::Hard(id), Err(e.clone()))),
        }
    }
    if steps.contains(&Step::Sites) {
        note(Step::Sites, turn(t, Layer::Sites, true, l).map(|_| ()));
    }
    let mut text = String::new();
    if !good.is_empty() {
        text = format!("{} {}.", t.tx("Feito:", "Done:"), good.join(", "));
    }
    if steps.contains(&Step::Hard("smb1")) && good.contains(&parts::hard_words(t, "smb1").0) {
        text += t.tx(" O SMB antigo sai por completo depois de reiniciar.", " The old SMB is gone for good after a restart.");
    }
    if !bad.is_empty() {
        text = format!("{text} {} {}.", t.tx("Não deu certo:", "Did not work:"), bad.join("; ")).trim().into();
    }
    Done { good: bad.is_empty(), text, look }
}

/// A change that asks first: question, text, button and what to do.
struct Ask {
    title: String,
    text: String,
    button: String,
    run: Box<dyn FnOnce(&Live) -> Result<Done, String> + Send>,
}

struct Conn {
    c: net::Conn,
    program: String,
    listed: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum Kind {
    #[default]
    Site,
    Word,
    Brand,
    File,
}

type Programs = Result<(Vec<procscan::Found>, usize, usize), String>;

#[derive(Default)]
pub struct Page {
    view: View,
    /// Another view opened: from its top.
    moved: bool,
    seen: Known<Seen>,
    hard: Known<Result<Look, String>>,
    work: Task<Result<Done, String>>,
    /// The layer that is being changed.
    doing: Option<Layer>,
    ask: Option<Ask>,
    /// What is missing, with the yes or no of the person for each one.
    plan: Option<Vec<(Step, bool)>>,
    /// The layer under the mouse: its plate of the shield and its card light up together.
    over: Option<Layer>,
    msg: Msg,
    /// Lists of this kind were chosen again, and what is applied still has the ones from before.
    changed: Option<&'static str>,
    scan: Job<Programs>,
    found: Option<Programs>,
    /// The program the question is about, and the one being closed.
    ask_pid: Option<u32>,
    ending: Option<u32>,
    link: String,
    verdict: Option<Option<Verdict>>,
    link_job: Job<Option<Verdict>>,
    ips: Option<Arc<IpLists>>,
    ips_job: Job<IpLists>,
    conns: Known<Result<Vec<Conn>, String>>,
    conns_at: f64,
    filter: String,
    listening: bool,
    /// The program whose connections are open in the list.
    open: Option<String>,
    trackers: Option<String>,
    kind: Kind,
    rule: String,
    rule2: String,
    json: String,
    file: ui::Ask<Result<String, String>>,
    hash: ui::Ask<Result<feeds::Hash, String>>,
}

impl Page {
    fn busy(&self) -> bool {
        self.work.running()
    }
    fn to(&mut self, v: View) {
        if self.view != v {
            (self.view, self.moved, self.msg, self.ask, self.ask_pid) = (v, true, None, None, None);
        }
    }
    fn go(&mut self, ctx: &egui::Context, f: impl FnOnce(&Live) -> Result<Done, String> + Send + 'static) {
        if self.busy() {
            return;
        }
        self.msg = None;
        self.work.start(ctx, move |l| {
            let _busy = dh_core::proc::Busy::new("uma mudança da tela Segurança", "a change of the Security screen");
            f(l)
        });
    }
    fn switch(&mut self, ctx: &egui::Context, t: &I18n, which: Layer, on: bool) {
        self.doing = Some(which);
        let t = t.clone();
        self.go(ctx, move |l| turn(&t, which, on, l));
    }

    /// The four layers as they are now.
    fn layers(&self, t: &I18n) -> [State; 4] {
        let wait = || State::new(How::Reading, t.tx("Conferindo", "Checking"), "");
        let gone = || no_answer(t, "");
        let (a, b, c) = match self.seen.get() {
            Some(s) => (sites(t, s), attacks(t, s), files(t, s)),
            None if self.seen.lost() => (gone(), gone(), gone()),
            None => (wait(), wait(), wait()),
        };
        [a, b, c, if self.hard.lost() { gone() } else { windows(t, self.hard.get()) }]
    }

    /// Takes what the other threads finished.
    fn finish(&mut self, ctx: &egui::Context, t: &I18n) {
        self.seen.keep(ctx, |out| {
            out.send(look_at());
        });
        let first = self.hard.get().is_none();
        self.hard.keep(ctx, move |out| {
            if first && let Some(l) = Look::last() {
                out.send(Ok(l));
            }
            out.send(hardening::status().map(|s| Look::of(&s)));
        });
        if let Some(r) = self.work.poll() {
            let gone = matches!(&r, Ok(Ok(_))) || matches!(&r, Ok(Err(e)) if e == "closed");
            if let (Some(pid), true, Some(Ok(f))) = (self.ending.take(), gone, &mut self.found) {
                f.0.retain(|f| f.pid != pid);
            }
            self.doing = None;
            self.msg = match r {
                Ok(Ok(d)) => {
                    if let Some(l) = d.look {
                        self.hard.set(Ok(l));
                    }
                    if d.text.is_empty() {
                        None // the switch itself says it
                    } else {
                        activity::add("security", t.t("nav.security"), &d.text);
                        self.changed = None;
                        Some((d.good, d.text))
                    }
                }
                Ok(Err(e)) => Some((false, why(t, &e))),
                Err(()) => Some((false, t.t("secx.err.generic").into())),
            };
            self.seen.again();
            self.ips = None;
        }
        if let Some(r) = self.link_job.poll() {
            self.verdict = Some(r.unwrap_or_default());
        }
        if let Some(r) = self.scan.poll() {
            self.found = Some(r.unwrap_or_else(|()| Err(String::new())));
        }
        if let Some(r) = self.file.poll() {
            match r {
                Ok(s) => self.json = s,
                Err(e) => self.msg = Some((false, e)),
            }
        }
        if let Some(r) = self.hash.poll() {
            match r {
                Ok(h) => self.add_rule(ctx, t, feeds::Rules { file_hashes: vec![h], ..Default::default() }),
                Err(e) => self.msg = Some((false, e)),
            }
        }
    }

    /// The question of a change, and the list of what is missing.
    fn questions(&mut self, ctx: &egui::Context, t: &I18n) {
        if let Some(a) = self.ask.take() {
            match ui::confirm(ctx, t, "sec-ask", &a.title, &a.text, &a.button) {
                None => self.ask = Some(a),
                Some(true) => {
                    self.ending = self.ask_pid.take();
                    self.go(ctx, a.run);
                }
                Some(false) => self.ask_pid = None,
            }
        }
        if let Some(mut plan) = self.plan.take() {
            match hub::question(ctx, t, &mut plan) {
                None => self.plan = Some(plan),
                Some(false) => {}
                Some(true) => {
                    let steps: Vec<Step> = plan.into_iter().filter(|s| s.1).map(|s| s.0).collect();
                    let t = t.clone();
                    self.go(ctx, move |l| Ok(turn_on(&t, &steps, l)));
                }
            }
        }
    }
}

impl dh_core::Page for Page {
    fn open_tab(&mut self, t: &str) {
        self.to(match t {
            "sites" | "dns" | "blocklists" | "lists" => View::Sites,
            "firewall" | "attacks" => View::Attacks,
            "files" => View::Files,
            "hardening" => View::Windows,
            "processes" => View::Programs,
            "phishing" | "links" => View::Links,
            "network" => View::Network,
            "tracking" => View::Trackers,
            "custom" | "rules" => View::Rules,
            _ => View::Hub,
        });
    }

    /// Other pages change some of what this one shows.
    fn hidden(&mut self, _cx: &mut Cx) {
        self.seen.again();
    }

    /// Only once it was read; what is off here is a choice, not something wrong with the PC.
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        let l = self.layers(t);
        if self.seen.get().is_none() || l.iter().any(|s| s.how == How::Reading) {
            return None;
        }
        let on = l.iter().filter(|s| s.how == How::On).count();
        Some((format!("{on} {} 4", t.tx("de", "of")), if on == 4 { P.ok } else { P.muted }))
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (t, ctx) = (cx.t, ui.ctx().clone());
        self.finish(&ctx, t);
        if std::mem::take(&mut self.moved) {
            look::to_top(ui);
        }
        let back = match self.view {
            View::Hub => {
                self.hub(ui, cx);
                false
            }
            View::Sites => self.sites(ui, t),
            View::Attacks => self.attacks(ui, t),
            View::Files => self.files(ui, cx),
            View::Windows => self.windows(ui, cx),
            View::Programs => self.programs(ui, cx),
            View::Links => self.links(ui, t),
            View::Network => self.network(ui, t),
            View::Trackers => self.trackers(ui, t),
            View::Rules => self.rules(ui, t),
        };
        if back {
            self.to(View::Hub);
        }
        self.questions(&ctx, t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;

    #[test]
    fn names_and_blocking() {
        let (ok, bad) = domains("A.com\n\na.com\nhttp://x\n b.net ");
        assert_eq!((ok, bad), (vec!["a.com".to_string(), "b.net".into()], vec!["http://x".to_string()]));
        // only exact names count: "notdoubleclick.net" is another site
        let l = all_trackers(&["mine.com".into()]);
        assert!(l.contains(&"mine.com".to_string()) && !l.contains(&"facebook.com".to_string()));
        assert_eq!(blocked("0.0.0.0 notdoubleclick.net\n10.0.0.1 taboola.com\n", &l), 0);
        assert_eq!(blocked(&hosts::block_trackers("", &l).unwrap(), &l), l.len());
        for n in &l {
            assert!(feeds::domain(n).is_some(), "{n}");
        }
    }

    /// A PC with nothing of DarkHub on, connected by cable.
    pub(super) fn bare() -> Seen {
        let card = dns::Card { guid: "{a}".into(), name: "Ethernet".into(), servers: vec!["192.168.0.1".into()], ..Default::default() };
        Seen {
            cards: Ok(vec![card]), dns_kept: false, hosts: Ok(InHosts::default()), fire: Ok((feeds::Barred::default(), Some(true))), lists: Default::default(), rules: Default::default(), own: vec![], known: 0, guard: Guard::Off,
            folders: 2, defender: Some(false),
        }
    }
    pub(super) fn filtered(name: &str) -> dns::Card {
        dns::Card { guid: name.into(), name: name.into(), servers: DNS[0].1.map(String::from).to_vec(), ..Default::default() }
    }

    #[test]
    fn a_layer_is_only_on_when_all_of_it_works() {
        let t = I18n::new(Lang::Pt);
        let how = |s: &Seen| [sites(&t, s).how, attacks(&t, s).how, files(&t, s).how];
        assert_eq!(how(&bare()), [How::Off; 3]);
        // one of two networks still asks the old DNS
        let mut s = bare();
        s.cards.as_mut().unwrap().push(filtered("Wi-Fi"));
        assert_eq!(sites(&t, &s).how, How::Partial);
        s.cards = Ok(vec![filtered("Wi-Fi")]);
        assert_eq!(sites(&t, &s), State::new(How::On, "Ligada", "O DNS Quad9 recusa sites de vírus e golpes"));
        // rules that the firewall does not use protect nobody
        s.fire = Ok((feeds::Barred { rules: 4, on: 4, addresses: 1500 }, Some(false)));
        assert_eq!((attacks(&t, &s).how, attacks(&t, &s).word.as_str()), (How::Partial, "Sem efeito"));
        s.fire = Ok((feeds::Barred { rules: 4, on: 3, addresses: 1500 }, Some(true)));
        assert_eq!(attacks(&t, &s).how, How::Partial);
        s.fire = Ok((feeds::Barred { rules: 4, on: 4, addresses: 1500 }, Some(true)));
        assert_eq!(attacks(&t, &s), State::new(How::On, "Ligada", "O Firewall barra 1.500 endereços, na entrada e na saída"));
        // the guard without lists recognises nothing
        for (g, h) in [(Guard::Blind, How::Partial), (Guard::Nowhere, How::Partial), (Guard::On, How::On)] {
            s.guard = g;
            assert_eq!(files(&t, &s).how, h);
        }
        assert!(files(&t, &s).line.contains("com o DarkHub aberto"), "the condition stays in sight");
        // Windows did not answer: neither on nor off
        s.cards = Err("x".into());
        assert_eq!(sites(&t, &s).how, How::Unknown);
    }

    fn hard(defender: bool, on: &[&str]) -> Result<Look, String> {
        let on: serde_json::Map<String, serde_json::Value> = hardening::ITEMS.iter().map(|i| (i.id.to_string(), on.contains(&i.id).into())).collect();
        Ok(serde_json::from_value(serde_json::json!({ "defender": defender, "on": on, "asr": "off" })).unwrap())
    }

    #[test]
    fn two_of_five_is_not_green() {
        for l in [Lang::Pt, Lang::En] {
            let t = I18n::new(l);
            assert_eq!(windows(&t, None).how, How::Reading);
            let some = hard(true, &["pua", "smb1"]);
            let s = windows(&t, Some(&some));
            assert_eq!((s.how, s.color()), (How::Partial, P.warn));
            assert!(s.word == "2 de 6" || s.word == "2 of 6", "{}", s.word);
            let all = hard(false, &["smartscreen", "smb1", "llmnrNetbios", "psLogging"]);
            assert_eq!(windows(&t, Some(&all)).color(), P.ok);
            assert_eq!(windows(&t, Some(&hard(false, &[]))).how, How::Off);
            assert_eq!(windows(&t, Some(&Err("timeout".into()))).how, How::Unknown);
        }
    }

    #[test]
    fn only_what_is_missing_is_offered() {
        let t = I18n::new(Lang::Pt);
        let l = hard(false, &["smartscreen", "smb1"]);
        assert_eq!(missing(&bare(), Some(&l), &t), [Step::Sites, Step::Attacks, Step::Files, Step::Hard("llmnrNetbios"), Step::Hard("psLogging")]);
        // still being read: not offered yet
        assert_eq!(missing(&bare(), None, &t).len(), 3);
        let on = Seen { cards: Ok(vec![filtered("Wi-Fi")]), fire: Ok((feeds::Barred { rules: 2, on: 2, addresses: 9 }, Some(true))), guard: Guard::On, ..bare() };
        assert!(missing(&on, Some(&hard(false, &["smartscreen", "smb1", "llmnrNetbios", "psLogging"])), &t).is_empty());
        // without a network there is no DNS to change, and new rules do not help a firewall that is off
        let s = Seen { cards: Ok(vec![]), fire: Ok((feeds::Barred { rules: 2, on: 2, addresses: 9 }, Some(false))), ..bare() };
        assert_eq!(missing(&s, None, &t), [Step::Files]);
    }

    #[test]
    fn old_names_of_the_tabs_still_open_something() {
        use dh_core::Page as _;
        let mut p = Page::default();
        for (tab, v) in [("blocklists", View::Sites), ("lists", View::Sites), ("hardening", View::Windows), ("processes", View::Programs), ("phishing", View::Links), ("network", View::Network), ("tracking", View::Trackers), ("custom", View::Rules), ("", View::Hub)] {
            p.open_tab(tab);
            assert_eq!(p.view, v, "{tab}");
        }
    }

    /// Reads this PC, changes nothing.
    #[test]
    fn reads_this_pc_in_a_moment() {
        look_at();
        let start = std::time::Instant::now();
        let s = look_at();
        println!("{:?}\n{s:?}", start.elapsed());
        assert!(s.cards.is_ok() && s.hosts.is_ok() && s.fire.is_ok());
    }
}
