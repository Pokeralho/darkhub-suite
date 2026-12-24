//! Security screen: community lists, Windows protections, running programs, links, connections and trackers.
use crate::feeds::{self, IpLists, SOURCES};
use crate::hardening::{self, ITEMS, Status};
use crate::links::{self, Flag, Verdict};
use crate::procscan::{self, Sign};
use crate::{Msg, Task, activity, hosts, net};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, settings, sys};
use eframe::egui::{self, RichText, Ui};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::net::{Ipv4Addr, Ipv6Addr};

#[derive(Clone, Copy, PartialEq, Default, Debug)]
enum Tab {
    #[default]
    Overview,
    Lists,
    Hardening,
    Processes,
    Links,
    Network,
    Tracking,
    Rules,
}

/// Blocked by "block trackers". facebook.com itself stays out: blocking it takes the whole site down.
const TRACKERS: [&str; 21] = [
    "doubleclick.net", "google-analytics.com", "analytics.google.com", "googletagmanager.com", "connect.facebook.net", "ads.twitter.com", "scorecardresearch.com", "quantserve.com", "adnxs.com", "mathtag.com", "bluekai.com", "krxd.net",
    "demdex.net", "omtrdc.net", "everesttech.net", "pixel.rubiconproject.com", "pubmatic.com", "openx.net", "adroll.com", "taboola.com", "outbrain.com",
];

/// Name, IPv4 and IPv6 servers (from each provider's own page) and what it blocks.
const DNS: [(&str, [&str; 2], [&str; 2], &str); 4] = [
    ("Quad9", ["9.9.9.9", "149.112.112.112"], ["2620:fe::fe", "2620:fe::9"], "secx.dns.malware"),
    ("Cloudflare Security", ["1.1.1.2", "1.0.0.2"], ["2606:4700:4700::1112", "2606:4700:4700::1002"], "secx.dns.malware"),
    ("Cloudflare Family", ["1.1.1.3", "1.0.0.3"], ["2606:4700:4700::1113", "2606:4700:4700::1003"], "secx.dns.family"),
    ("AdGuard DNS", ["94.140.14.14", "94.140.15.15"], ["2a10:50c0::ad1:ff", "2a10:50c0::ad2:ff"], "secx.dns.ads"),
];

#[derive(Default, Clone)]
struct Layers {
    hosts: Option<usize>,
    trackers: bool,
    old_shield: bool,
    firewall: Option<usize>,
    error: String,
}

fn layers() -> Layers {
    let mut l = Layers::default();
    match hosts::read() {
        Ok(h) => {
            l.hosts = hosts::community_count(&h.text);
            l.trackers = hosts::tracking(&h);
            l.old_shield = hosts::has(&h.text, hosts::OLD_SHIELD);
        }
        Err(e) => l.error = e,
    }
    match feeds::firewall() {
        Ok((n, _)) => l.firewall = Some(n),
        Err(e) => l.error = e,
    }
    l
}

#[derive(Clone, Serialize, Deserialize, Default, PartialEq, Debug)]
struct Card {
    index: u32,
    guid: String,
    name: String,
    #[serde(default)]
    servers: Vec<String>,
    /// What the user typed in Windows; empty when it comes from the router.
    #[serde(default)]
    fixed: String,
    /// Whether the card uses IPv6.
    #[serde(default)]
    v6: bool,
    #[serde(default)]
    servers6: Vec<String>,
    /// Like `fixed`. None: kept by a version that did not touch IPv6.
    #[serde(default)]
    fixed6: Option<String>,
}
impl Card {
    /// Windows asks both families: with only IPv4 on the filter, IPv6 would still answer for the blocked sites.
    fn uses(&self, a: [&str; 2]) -> bool {
        let v6 = DNS.iter().find(|d| d.1 == a).map(|d| d.2);
        self.servers.first().is_some_and(|s| s == a[0]) && (!self.v6 || v6.is_none_or(|v| self.servers6.first().is_some_and(|s| s.parse::<Ipv6Addr>().ok() == v[0].parse().ok())))
    }
}

/// What to undo to: a card seen for the first time is added, and what is already kept is not replaced.
fn keep(old: &mut Vec<Card>, now: &[Card]) {
    for c in now {
        match old.iter_mut().find(|o| o.guid == c.guid) {
            Some(o) => o.fixed6 = o.fixed6.take().or(c.fixed6.clone()),
            None => old.push(c.clone()),
        }
    }
}

fn dns() -> Result<Vec<Card>, String> {
    let v = crate::ps_json(&["dnsCurrent"], &json!({}), 150)?;
    Ok(crate::list(&v).into_iter().map(|c| Card {
        index: c["index"].as_u64().unwrap_or(0) as u32,
        guid: crate::text(&c, "guid").into(),
        name: crate::text(&c, "name").into(),
        servers: crate::list(&c["servers"]).iter().filter_map(|s| s.as_str().map(String::from)).collect(),
        fixed: crate::text(&c, "fixed").into(),
        v6: c["v6"] == true,
        servers6: crate::list(&c["servers6"]).iter().filter_map(|s| s.as_str().map(String::from)).collect(),
        fixed6: Some(crate::text(&c, "fixed6").into()),
    }).collect())
}

fn addresses<T: std::str::FromStr>(fixed: &str) -> Vec<&str> {
    fixed.split([',', ' ']).filter(|s| s.parse::<T>().is_ok()).collect()
}

/// Changes the DNS of every connected card; the first change keeps what was there.
pub fn dns_use(to: Option<[&str; 2]>) -> Result<(), String> {
    if !sys::elevated() {
        return Err("administrator".into());
    }
    let now = dns()?;
    let mut old: Vec<Card> = settings::load("dns-previous");
    if to.is_some() {
        keep(&mut old, &now);
        settings::save("dns-previous", &old).map_err(|e| e.to_string())?;
    } else if old.is_empty() {
        return Err("no-snapshot".into());
    }
    for c in &now {
        let (servers, servers6): (Vec<&str>, Option<Vec<&str>>) = match to {
            Some(s) => (s.to_vec(), DNS.iter().find(|d| d.1 == s && c.v6).map(|d| d.2.to_vec())),
            None => match old.iter().find(|o| o.guid == c.guid) {
                Some(o) => (addresses::<Ipv4Addr>(&o.fixed), o.fixed6.as_deref().map(addresses::<Ipv6Addr>)),
                None => continue,
            },
        };
        crate::ps(&["dnsSet"], &json!({ "index": c.index, "guid": c.guid, "servers": servers, "servers6": servers6 }), 150)?;
        if to.is_none() {
            // one by one: a card that is not connected now keeps its way back for later
            old.retain(|o| o.guid != c.guid);
            settings::save("dns-previous", &old).map_err(|e| e.to_string())?;
        }
    }
    if let Some(s) = to {
        if !dns()?.iter().all(|c| c.uses(s)) {
            return Err("not-effective".into());
        }
    } else if let Some(o) = old.first() {
        return Err(format!("dns-offline:{}", o.name));
    }
    Ok(())
}

fn custom_trackers() -> Vec<String> {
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

fn all_trackers(own: &[String]) -> Vec<String> {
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

/// A change that asks first: question, text, button and what to do.
struct Ask {
    title: String,
    text: String,
    button: String,
    run: Box<dyn FnOnce() -> Result<String, String> + Send>,
}

struct Conn {
    c: net::Conn,
    program: String,
    listed: String,
}

#[derive(Default)]
pub struct Page {
    tab: Tab,
    layers: Option<Layers>,
    layers_job: Job<Layers>,
    state: Option<feeds::State>,
    status: Option<Result<Status, String>>,
    status_job: Job<Result<Status, String>>,
    block: bool,
    dns: Option<Result<Vec<Card>, String>>,
    dns_job: Job<Result<Vec<Card>, String>>,
    dns_saved: bool,
    /// Text for the message when it works: already translated.
    work: Task<Result<String, String>>,
    ask: Option<Ask>,
    /// The process the question above is about, and the one being closed.
    ask_pid: Option<u32>,
    ending: Option<u32>,
    /// Items of Protections with something to restore.
    kept: Vec<String>,
    scan: Job<Result<(Vec<procscan::Found>, usize, usize), String>>,
    found: Option<Result<(Vec<procscan::Found>, usize, usize), String>>,
    link: String,
    verdict: Option<Option<Verdict>>,
    link_job: Job<Option<Verdict>>,
    conns: Option<Result<Vec<Conn>, String>>,
    conns_job: Job<Result<Vec<Conn>, String>>,
    conns_at: f64,
    filter: String,
    listening: bool,
    trackers: Option<String>,
    rules_text: String,
    rules: Option<feeds::Rules>,
    msg: Msg,
}

impl Page {
    fn busy(&self) -> bool {
        self.work.running()
    }
    fn go(&mut self, ctx: &egui::Context, f: impl FnOnce() -> Result<String, String> + Send + 'static) {
        self.msg = None;
        self.work.start(ctx, move |_| {
            let _busy = dh_core::proc::Busy::new("uma mudança da tela Segurança", "a change of the Security screen");
            f()
        });
    }

    fn overview(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let l = self.layers.clone();
        let st = self.state.clone().unwrap_or_default();
        ui::section(ui, t.t("secx.ov.title"));
        let on = [l.as_ref().is_some_and(|l| l.hosts.is_some()), l.as_ref().is_some_and(|l| l.firewall.is_some_and(|n| n > 0)), st.hashes_on];
        ui::help(ui, &t.t("secx.header.layers").replace("{n}", &on.iter().filter(|x| **x).count().to_string()));
        let reading = t.tx("Lendo...", "Reading...").to_string();
        let hosts = l.as_ref().map_or(reading.clone(), |l| l.hosts.map_or(t.t("secx.inactive").into(), |n| format!("{n} {}", t.t("secx.bl.domains"))));
        let fw = l.as_ref().map_or(reading, |l| l.firewall.map_or("--".into(), |n| if n == 0 { t.t("secx.inactive").into() } else { format!("{n} {}", t.t("secx.bl.rules")) }));
        let done = self.status.as_ref().and_then(|s| s.as_ref().ok()).map(|s| (s.on.values().filter(|x| **x == Some(true)).count(), s.on.values().filter(|x| x.is_some()).count()));
        let mut open = None;
        for (i, (k, v, on, tab)) in [
            ("secx.ov.hosts", hosts, on[0], Tab::Lists),
            ("secx.ov.firewall", fw, on[1], Tab::Lists),
            ("secx.ov.hashes", t.t(if on[2] { "secx.active" } else { "secx.inactive" }).into(), on[2], Tab::Lists),
            ("secx.ov.hardening", done.map_or("...".into(), |(a, b)| format!("{a}/{b} {}", t.t("secx.hd.appliedCount"))), done.is_some_and(|d| d.0 > 0), Tab::Hardening),
        ].into_iter().enumerate() {
            ui::card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui::icon(ui, if on { "ShieldCheck" } else { "Shield" }, 18.0, if on { P.ok } else { P.muted });
                    crate::row(ui, t.t(k), &v, |ui| {
                        ui.push_id(i, |ui| if ui::button(ui, t.tx("Ver", "View"), true).clicked() { open = Some(tab) });
                    });
                });
            });
        }
        if let Some(o) = open {
            self.tab = o;
        }
        if let Some(l) = &l {
            if !l.error.is_empty() {
                ui::notice(ui, P.warn, &crate::explain(t, &l.error));
            }
            if l.old_shield {
                ui::card(ui, |ui| {
                    crate::row(ui, t.t("secx.legacy.title"), t.tx("Um bloco antigo do DarkHub ainda está no arquivo hosts. As listas da comunidade fazem o trabalho dele.", "An old DarkHub block is still in the hosts file. The community lists do its job."), |ui| {
                        if ui::button(ui, t.t("secx.legacy.remove"), !self.busy() && sys::elevated()).clicked() {
                            let ok = t.t("secx.legacy.removed").to_string();
                            self.go(ui.ctx(), move || hosts::change(|h| hosts::strip(&h.text, hosts::OLD_SHIELD)).map(|()| ok));
                        }
                    });
                });
            }
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui::button(ui, t.t("dashboard.sec.open"), true).clicked() {
                sys::open_settings("windowsdefender:");
            }
            if ui::button(ui, t.t("rt.prot.title"), true).clicked() {
                *cx.go = Some("realtime");
            }
        });
    }

    fn dns_panel(&mut self, ui: &mut Ui, t: &I18n) {
        if self.dns.is_none() && !self.dns_job.running() {
            self.dns_job.start(ui.ctx(), dns);
        }
        if let Some(r) = self.dns_job.poll() {
            self.dns = Some(r.unwrap_or_else(|()| Err(String::new())));
            self.dns_saved = !settings::load::<Vec<Card>>("dns-previous").is_empty();
        }
        ui::section(ui, t.t("secx.dns.title"));
        ui::help(ui, t.t("secx.dns.desc"));
        let cards = self.dns.as_ref().and_then(|d| d.as_ref().ok()).cloned().unwrap_or_default();
        let ready = !cards.is_empty() && !self.busy() && sys::elevated();
        for (name, a, _, what) in DNS {
            let active = !cards.is_empty() && cards.iter().all(|c| c.uses(a));
            crate::row(ui, &format!("{name}  {}", a[0]), t.t(what), |ui| {
                if active {
                    ui.label(RichText::new(t.t("secx.active")).color(P.ok));
                } else if ui.push_id(name, |ui| ui::button(ui, t.t("secx.dns.use"), ready)).inner.clicked() {
                    let ok = t.t("secx.dns.applied").replace("{n}", name);
                    self.go(ui.ctx(), move || dns_use(Some(a)).map(|()| ok));
                }
            });
        }
        let now: Vec<String> = cards.iter().map(|c| format!("{}: {}{}", c.name, if c.servers.is_empty() { "--".into() } else { c.servers.iter().chain(c.servers6.iter().filter(|_| c.fixed6.as_ref().is_some_and(|f| !f.is_empty()))).cloned().collect::<Vec<_>>().join(", ") }, if c.fixed.is_empty() { format!(" ({})", t.t("secx.dns.auto")) } else { String::new() })).collect();
        match &self.dns {
            Some(Err(e)) => ui::notice(ui, P.warn, &crate::explain(t, e)),
            _ => { ui::help(ui, &format!("{} {}", t.t("secx.dns.current"), if now.is_empty() { "--".into() } else { now.join("; ") })); }
        }
        if ui::button(ui, t.t("secx.dns.undo"), ready && self.dns_saved).clicked() {
            let ok = t.t("secx.dns.restored").to_string();
            self.go(ui.ctx(), move || dns_use(None).map(|()| ok));
        }
    }

    fn lists(&mut self, ui: &mut Ui, t: &I18n) {
        ui::admin_gate(ui, t, "security");
        self.dns_panel(ui, t);
        let st = self.state.clone().unwrap_or_default();
        let l = self.layers.clone().unwrap_or_default();
        let admin = sys::elevated() && !self.busy();
        let mut change = None;
        for (kind, title, desc) in [("hosts", "secx.bl.hostsTitle", "secx.bl.hostsDesc"), ("ip", "secx.bl.ipTitle", "secx.bl.ipDesc"), ("hash", "secx.bl.hashTitle", "secx.bl.hashDesc")] {
            ui.add_space(12.0);
            ui::section(ui, t.t(title));
            ui::help(ui, t.t(desc));
            let count: usize = SOURCES.iter().filter(|s| s.kind == kind && st.on(s)).map(|s| st.feeds.get(&s.id).map_or(0, |f| f.count)).sum();
            ui.push_id(kind, |ui| ui.horizontal_wrapped(|ui| {
                if ui::button(ui, t.t("secx.bl.updateEnabled"), !self.busy()).clicked() {
                    let text = t.t("secx.bl.updated").to_string();
                    self.go(ui.ctx(), move || {
                        let (ok, bad) = feeds::update_enabled(Some(kind));
                        let s = text.replace("{ok}", &ok.to_string()).replace("{total}", &(ok + bad).to_string());
                        if bad > 0 { Err(s) } else { Ok(s) }
                    });
                }
                match kind {
                    "hosts" | "ip" => {
                        let on = if kind == "hosts" { l.hosts.is_some() } else { l.firewall.is_some_and(|n| n > 0) };
                        if ui::primary(ui, t.t(if on { "secx.bl.reapply" } else { "secx.apply" }), admin && count > 0).clicked() {
                            let ok = t.t("secx.bl.applied").to_string();
                            let mut text = if kind == "hosts" {
                                t.tx("Os domínios das listas ligadas entram num bloco próprio do arquivo hosts. O arquivo atual é copiado antes.", "The domains of the lists that are on go into a block of their own in the hosts file. The current file is copied first.").to_string()
                            } else {
                                t.tx("O DarkHub cria regras de bloqueio próprias no Firewall do Windows. As suas regras não mudam.", "DarkHub creates blocking rules of its own in Windows Firewall. Your rules do not change.").to_string()
                            };
                            if kind == "hosts" && count > hosts::WARN {
                                text += "\n\n";
                                text += t.t("secx.bl.bigWarn");
                            }
                            self.ask = Some(Ask { title: t.t(title).into(), text, button: t.t("secx.apply").into(), run: Box::new(move || (if kind == "hosts" { feeds::apply_hosts() } else { feeds::apply_firewall() }).map(|n| ok.replace("{n}", &n.to_string()))) });
                        }
                        if on && ui::button(ui, t.t("secx.restore"), admin).clicked() {
                            let ok = t.t("secx.restored").to_string();
                            self.go(ui.ctx(), move || (if kind == "hosts" { feeds::remove_hosts() } else { feeds::remove_firewall() }).map(|()| ok));
                        }
                    }
                    _ => {
                        let mut on = st.hashes_on;
                        if dh_core::ui::check(ui, &mut on, t.t("secx.bl.use")).changed() {
                            change = Some((None, on));
                        }
                    }
                }
            }));
            for s in SOURCES.iter().filter(|s| s.kind == kind) {
                let f = st.feeds.get(&s.id).cloned().unwrap_or_default();
                                let unit = t.t(match kind { "hosts" => "secx.bl.domains", "ip" => "secx.bl.addresses", _ => "secx.bl.hashes" });
                let when = f.updated.map_or(t.t("secx.bl.never").to_string(), |d| format!("{} {unit} · {}", f.count, crate::when(d)));
                let mut d = format!("{when} · {} {}", t.t("secx.bl.license"), s.license);
                if !f.error.is_empty() {
                    d += &format!("\n{}", f.error);
                }
                crate::row(ui, &s.name, &d, |ui| {
                    ui.push_id(&s.id, |ui| {
                        if ui::button(ui, t.t("secx.bl.updateOne"), !self.busy()).clicked() {
                            let ok = t.t("secx.done").to_string();
                            self.go(ui.ctx(), move || feeds::update(s).map(|n| format!("{ok} {n}")));
                        }
                        if ui.link(t.t("secx.bl.source")).on_hover_text(&s.homepage).clicked() {
                            sys::open_url(&s.homepage);
                        }
                        let mut on = st.on(s);
                        if dh_core::ui::check(ui, &mut on, t.t("secx.bl.use")).on_hover_text(&s.note).changed() {
                            change = Some((Some(s.id.clone()), on));
                        }
                    });
                });
                ui.add_space(3.0);
            }
        }
        if let Some((id, on)) = change {
            let r = feeds::edit(|s| match id {
                Some(id) => s.feeds.entry(id).or_default().enabled = Some(on),
                None => s.hashes_on = on,
            });
            self.msg = r.err().map(|e| (false, e));
            self.state = None;
        }
        ui.add_space(8.0);
        ui::help(ui, t.t("secx.bl.footer"));
    }

    fn hardening(&mut self, ui: &mut Ui, t: &I18n) {
        ui::admin_gate(ui, t, "security");
        let Some(st) = &self.status else {
            dh_core::ui::spinner(ui);
            return;
        };
        let st = match st {
            Ok(s) => s,
            Err(e) => {
                ui::notice(ui, P.bad, &crate::explain(t, e));
                if ui::button(ui, t.t("secx.refresh"), true).clicked() {
                    self.status = None;
                }
                return;
            }
        };
        ui::help(ui, t.t(if st.defender { "secx.hd.defenderOn" } else { "secx.hd.defenderOff" }));
        let saved = &self.kept;
        let ready = sys::elevated() && !self.busy();
        let mut run: Option<(&'static str, bool)> = None;
        for i in &ITEMS {
            let on = st.on[i.id];
            ui::card(ui, |ui| {
                let mut d = t.t(&format!("secx.hd.{}.desc", i.id)).to_string();
                if i.reboot {
                    d += " ";
                    d += t.t("secx.hd.reboot");
                }
                crate::row(ui, t.t(&format!("secx.hd.{}.name", i.id)), &d, |ui| {
                    ui.push_id(i.id, |ui| {
                        if saved.iter().any(|k| k == i.id) && ui::button(ui, t.t("secx.restore"), ready).clicked() {
                            run = Some((i.id, false));
                        }
                        let audit = i.id == "asr" && on.is_some() && st.asr == "audit";
                        let done = if i.id == "asr" { st.asr == if self.block { "block" } else { "audit" } } else { on == Some(true) };
                        if !done && ui::button(ui, t.t("secx.apply"), ready && (!i.defender || st.defender)).clicked() {
                            run = Some((i.id, true));
                        }
                        let (s, c) = match on {
                            _ if audit => (t.tx("Só auditando: registra, mas não bloqueia", "Audit only: records, but does not block"), P.warn),
                            Some(true) => (t.t("secx.applied"), P.ok),
                            Some(false) => (t.t("secx.notApplied"), P.muted),
                            None => (t.t("secx.unavailable"), P.muted),
                        };
                        ui.label(RichText::new(s).size(12.0).color(c));
                    });
                });
                if i.id == "asr" {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(t.t("secx.hd.asrModeLabel")).color(P.muted));
                        dh_core::ui::choice(ui, &mut self.block, false, t.t("secx.hd.asrMode.audit"));
                        dh_core::ui::choice(ui, &mut self.block, true, t.t("secx.hd.asrMode.block"));
                        if st.asr == "partial" {
                            ui.label(t.t("secx.hd.asrMode.partial"));
                        }
                    });
                }
            });
        }
        if let Some((id, apply)) = run {
            let i = ITEMS.iter().find(|i| i.id == id).expect("from the list");
            let block = self.block;
            let name = t.t(&format!("secx.hd.{id}.name")).to_string();
            let done = t.t(if !apply { "secx.restored" } else if i.reboot { "secx.hd.appliedReboot" } else { "secx.done" }).to_string();
            let mut text = t.t(&format!("secx.hd.{id}.desc")).to_string();
            if i.warn {
                text = format!("{}\n\n{text}", t.t(&format!("secx.hd.{id}.warn")));
            }
            let f = move || (if apply { hardening::apply(id, block) } else { hardening::restore(id) }).map(|_| done);
            if apply {
                self.ask = Some(Ask { title: name, text, button: t.t("secx.apply").into(), run: Box::new(f) });
            } else {
                self.go(ui.ctx(), f);
            }
        }
    }

    fn processes(&mut self, ui: &mut Ui, t: &I18n) {
        ui::help(ui, t.tx("Procura programas abertos sem assinatura, comprimidos, rodando de pastas temporárias ou com nome de parte do Windows. São sinais que merecem atenção, não prova de vírus.", "Looks for running programs that are unsigned, packed, started from temporary folders or named like a part of Windows. These are signs worth a look, not proof of a virus."));
        if let Some(r) = self.scan.poll() {
            self.found = Some(r.unwrap_or_else(|()| Err(String::new())));
        }
        let busy = self.scan.running();
        if ui::primary(ui, t.t(if busy { "secx.proc.scanning" } else { "secx.proc.scan" }), !busy).clicked() {
            self.scan.start(ui.ctx(), procscan::scan);
        }
        if busy {
            dh_core::ui::spinner(ui);
        }
        match &self.found {
            None => { if !busy { ui::help(ui, t.t("secx.proc.empty")); } }
            Some(Err(e)) => ui::notice(ui, P.bad, &format!("{} {}", t.t("secx.proc.scanFailed"), crate::explain(t, e))),
            Some(Ok((l, files, hidden))) => {
                let mut s = format!("{files} {}", t.tx("programas conferidos", "programs checked"));
                if *hidden > 0 {
                    s += &format!("; {hidden} {}", t.tx("processos protegidos não puderam ser lidos", "protected processes could not be read"));
                }
                ui::help(ui, &s);
                if l.is_empty() {
                    ui::notice(ui, P.ok, t.t("secx.proc.clean"));
                }
                for f in l {
                    let signs: Vec<&str> = f.signs.iter().map(|s| match s {
                        Sign::NotSigned => t.tx("sem assinatura digital", "no digital signature"),
                        Sign::BadSignature => t.tx("assinatura inválida: o arquivo mudou ou não é confiável", "invalid signature: the file changed or is not trusted"),
                        Sign::Temp => t.tx("roda de uma pasta temporária", "runs from a temporary folder"),
                        Sign::Downloads => t.tx("roda da pasta Downloads", "runs from the Downloads folder"),
                        Sign::Packed => t.tx("conteúdo comprimido ou cifrado", "compressed or encrypted contents"),
                        Sign::Impostor => t.tx("usa o nome de um programa do Windows fora da pasta dele", "uses the name of a Windows program outside its folder"),
                    }).collect();
                    ui::card(ui, |ui| {
                        crate::row(ui, &format!("{} (PID {})", f.name, f.pid), &format!("{}\n{} · {}", signs.join("; "), f.path, t.bytes(f.mem as f64)), |ui| {
                            ui.push_id(f.pid, |ui| {
                                if ui::button(ui, t.t("secx.proc.kill"), !self.work.running()).clicked() {
                                    let (pid, path) = (f.pid, f.path.clone());
                                    let ok = t.t("secx.done").to_string();
                                    self.ask_pid = Some(pid);
                                    self.ask = Some(Ask { title: t.t("secx.proc.killConfirm").replace("{name}", &f.name).replace("{pid}", &pid.to_string()), text: format!("{path}\n\n{}", t.tx("O que não foi salvo nele se perde.", "Anything unsaved in it is lost.")), button: t.t("secx.proc.kill").into(), run: Box::new(move || procscan::end(pid, &path).map(|()| ok)) });
                                }
                                if ui::button(ui, t.tx("Mostrar arquivo", "Show file"), true).clicked() {
                                    sys::show_in_folder(std::path::Path::new(&f.path));
                                }
                                ui.label(RichText::new(format!("{} {}", t.t("secx.proc.risk"), f.score)).color(if f.score >= 70 { P.bad } else { P.warn }));
                            });
                        });
                    });
                }
            }
        }
    }

    fn links(&mut self, ui: &mut Ui, t: &I18n) {
        ui::help(ui, t.tx("Confere o endereço neste PC, sem abrir o site: compara com as listas baixadas e com truques comuns de golpe.", "Checks the address on this PC without opening the site: it compares it with the downloaded lists and with common scam tricks."));
        if let Some(r) = self.link_job.poll() {
            self.verdict = Some(r.unwrap_or_default());
        }
        ui.horizontal(|ui| {
            let l = ui.label(t.t("secx.url.input"));
            let r = ui.add(egui::TextEdit::singleline(&mut self.link).hint_text("https://").desired_width(ui.available_width() - 160.0)).labelled_by(l.id);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui::primary(ui, t.t("secx.url.scan"), !self.link.trim().is_empty() && !self.link_job.running()).clicked() || enter) && !self.link.trim().is_empty() {
                let link = self.link.clone();
                self.link_job.start(ui.ctx(), move || links::check(&link, &feeds::rules(), feeds::lookup));
            }
        });
        match &self.verdict {
            None => {}
            Some(None) => ui::notice(ui, P.warn, t.tx("Isto não é um endereço da web.", "This is not a web address.")),
            Some(Some(v)) => {
                let (k, c) = if v.score >= 70 { ("MALICIOUS", P.bad) } else if v.score >= 35 { ("SUSPICIOUS", P.warn) } else { ("CLEAN", P.ok) };
                ui::card(ui, |ui| {
                    ui.label(RichText::new(t.t(&format!("secx.url.verdict.{k}"))).font(theme::semibold(16.0)).color(c));
                    ui.label(RichText::new(&v.host).font(theme::mono(13.0)));
                    if v.flags.is_empty() {
                        ui::help(ui, &format!("{} {}", t.t("secx.url.noFlags"), t.tx("Isso não garante que o site seja seguro.", "This does not guarantee the site is safe.")));
                    }
                    for f in &v.flags {
                        ui.label(match f {
                            Flag::Ip => t.tx("Usa um número IP no lugar de um nome.", "Uses an IP number instead of a name.").into(),
                            Flag::Punycode => t.tx("Usa letras de outros alfabetos, que imitam as comuns.", "Uses letters of other alphabets that imitate the usual ones.").into(),
                            Flag::Tld(x) => format!("{} .{x}", t.tx("Terminação muito usada em golpes:", "Ending often used in scams:")),
                            Flag::Brand(x) => format!("{} {x}.", t.tx("O nome imita", "The name imitates")),
                            Flag::Lure(x) => format!("{} \"{x}\".", t.tx("Tem uma isca comum:", "Has a common lure:")),
                            Flag::Http => t.tx("Não usa HTTPS: o que você digitar pode ser lido no caminho.", "Does not use HTTPS: what you type can be read on the way.").into(),
                            Flag::User => t.tx("Tem um @: o site de verdade é o que vem depois dele.", "Has an @: the real site is what comes after it.").into(),
                            Flag::Listed(x) => format!("{} {x}.", t.tx("Está na lista de golpes conhecidos:", "It is on a list of known scams:")),
                        });
                    }
                });
            }
        }
        if !SOURCES.iter().any(|s| s.kind == "hosts" && self.state.as_ref().is_some_and(|x| x.feeds.get(&s.id).is_some_and(|f| f.count > 0))) {
            ui::help(ui, t.tx("Nenhuma lista foi baixada ainda. Baixe em Listas da comunidade para conferir contra milhares de golpes conhecidos.", "No list has been downloaded yet. Download them in Community lists to check against thousands of known scams."));
        }
    }

    fn network(&mut self, ui: &mut Ui, t: &I18n) {
        let now = ui.input(|i| i.time);
        if (self.conns.is_none() || now - self.conns_at > 3.0) && !self.conns_job.running() {
            self.conns_at = now;
            self.conns_job.start(ui.ctx(), || {
                let l = net::connections()?;
                let s = crate::memory::processes();
                let lists = IpLists::load();
                let mut l: Vec<Conn> = l.into_iter().map(|c| Conn {
                    program: s.process(sysinfo::Pid::from_u32(c.pid)).map_or(String::new(), |p| p.name().to_string_lossy().into()),
                    listed: match c.remote.0 {
                        std::net::IpAddr::V4(ip) if c.state != "LISTENING" => lists.find(ip).unwrap_or("").into(),
                        _ => String::new(),
                    },
                    c,
                }).collect();
                l.sort_by_key(|c| (c.listed.is_empty(), !net::odd_port(&c.c), c.program.to_lowercase(), c.c.local.1));
                Ok(l)
            });
        }
        if let Some(r) = self.conns_job.poll() {
            self.conns = Some(r.unwrap_or_else(|()| Err(String::new())));
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text(t.t("secx.net.filter")).desired_width(320.0));
            dh_core::ui::check(ui, &mut self.listening, t.tx("Mostrar portas em escuta", "Show listening ports"));
        });
        let l = match &self.conns {
            None => {
                dh_core::ui::spinner(ui);
                return;
            }
            Some(Err(e)) => {
                ui::notice(ui, P.bad, &crate::explain(t, e));
                return;
            }
            Some(Ok(l)) => l,
        };
        let q = self.filter.trim().to_lowercase();
        let rows: Vec<&Conn> = l.iter().filter(|c| self.listening || c.c.state != "LISTENING").filter(|c| q.is_empty() || format!("{} {} {}:{} {}:{}", c.program, c.c.pid, c.c.local.0, c.c.local.1, c.c.remote.0, c.c.remote.1).to_lowercase().contains(&q)).collect();
        if rows.is_empty() {
            ui::help(ui, t.t("secx.net.noMatch"));
            return;
        }
        let head = [t.t("secx.proc.process"), t.t("secx.net.local"), t.t("secx.net.remote"), t.t("secx.net.state"), ""];
        crate::powershell::grid(ui, "sec-net", &head, &[190.0, 210.0, 230.0, 110.0, 200.0], rows.len(), 420.0, |i, c| {
            let r = rows[i];
            let at = |a: &(std::net::IpAddr, u16)| if a.0.is_ipv6() { format!("[{}]:{}", a.0, a.1) } else { format!("{}:{}", a.0, a.1) };
            let bad = !r.listed.is_empty();
            let s = match c {
                0 => format!("{} ({})", if r.program.is_empty() { "--" } else { &r.program }, r.c.pid),
                1 => at(&r.c.local),
                2 => if r.c.state == "LISTENING" { String::new() } else { at(&r.c.remote) },
                3 => r.c.state.into(),
                _ => if bad { format!("{}: {}", t.t("secx.net.listed"), r.listed) } else if net::odd_port(&r.c) { t.tx("porta incomum", "unusual port").into() } else { String::new() },
            };
            (s, if bad { P.bad } else if net::odd_port(&r.c) { P.warn } else { P.text })
        });
    }

    fn tracking(&mut self, ui: &mut Ui, t: &I18n) {
        ui::admin_gate(ui, t, "security");
        let text = self.trackers.get_or_insert_with(|| custom_trackers().join("\n"));
        ui::help(ui, t.tx("Bloqueia no arquivo hosts os endereços mais usados para acompanhar você entre sites. Os sites continuam abrindo.", "Blocks in the hosts file the addresses most used to follow you between sites. The sites keep opening."));
        ui.label(RichText::new(t.t("secx.tracking.custom")).font(theme::medium(13.0)));
        ui.add(egui::TextEdit::multiline(text).desired_rows(5).desired_width(f32::INFINITY).font(theme::mono(12.5)).hint_text(t.t("secx.tracking.onePerLine")));
        let (own, bad) = domains(text);
        if !bad.is_empty() {
            ui::notice(ui, P.warn, &format!("{} {}", t.tx("Não são domínios e serão ignorados:", "These are not domains and will be ignored:"), bad.iter().take(5).cloned().collect::<Vec<_>>().join(", ")));
        }
        let on = self.layers.as_ref().is_some_and(|l| l.trackers);
        let ready = sys::elevated() && !self.busy();
        ui.horizontal(|ui| {
            if ui::primary(ui, t.t(if on { "secx.bl.reapply" } else { "secx.apply" }), ready).clicked() {
                let own = own.clone();
                let ok = t.t("secx.bl.applied").to_string();
                self.go(ui.ctx(), move || {
                    settings::save("security-trackers", &own).map_err(|e| e.to_string())?;
                    let l = all_trackers(&own);
                    hosts::change(|h| hosts::block_trackers(&h.text, &l))?;
                    Ok(ok.replace("{n}", &l.len().to_string()))
                });
            }
            if on && ui::button(ui, t.t("secx.restore"), ready).clicked() {
                let ok = t.t("secx.restored").to_string();
                self.go(ui.ctx(), move || hosts::change(|h| hosts::strip(&h.text, hosts::TRACK)).map(|()| ok));
            }
            if ui::button(ui, t.t("secx.tracking.save"), true).clicked() {
                self.msg = Some(match settings::save("security-trackers", &own) {
                    Ok(()) => (true, t.t("secx.tracking.saved").replace("{n}", &own.len().to_string())),
                    Err(e) => (false, e.to_string()),
                });
            }
            if ui::button(ui, t.tx("Conferir", "Check"), !self.busy()).clicked() {
                let own = own.clone();
                let (a, b) = (t.t("secx.tracking.known").to_string(), t.t("secx.tracking.blocked").to_string());
                self.go(ui.ctx(), move || {
                    let l = all_trackers(&own);
                    let n = blocked(&hosts::read()?.text, &l);
                    Ok(format!("{a}: {}. {b}: {n}.", l.len()))
                });
            }
        });
    }

    fn rules(&mut self, ui: &mut Ui, t: &I18n) {
        let r = self.rules.get_or_insert_with(feeds::rules).clone();
        ui::help(ui, t.tx("Seus próprios domínios de golpe, palavras, marcas e arquivos maliciosos, num arquivo JSON. Valem para o verificador de links e para a proteção em tempo real.", "Your own scam domains, words, brands and malicious files, in a JSON file. They count for the link checker and for real time protection."));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 28.0;
            ui::stat(ui, t.t("secx.community.domains"), &r.phishing_domains.len().to_string(), P.strong);
            ui::stat(ui, t.t("secx.community.brands"), &r.brands.len().to_string(), P.strong);
            ui::stat(ui, t.t("secx.community.hashes"), &r.file_hashes.len().to_string(), P.strong);
        });
        ui.add(egui::TextEdit::multiline(&mut self.rules_text).desired_rows(10).desired_width(f32::INFINITY).code_editor().hint_text(t.t("secx.community.paste")));
        ui.horizontal(|ui| {
            if ui::primary(ui, t.t("secx.community.importBtn"), !self.rules_text.trim().is_empty()).clicked() {
                match feeds::parse_rules(&self.rules_text) {
                    Ok((new, bad)) => {
                        let mut s = t.t("secx.community.imported").replace("{n}", &new.phishing_domains.len().to_string());
                        if bad > 0 {
                            s += &format!(" {bad} {}", t.tx("itens inválidos ficaram de fora.", "invalid items were left out."));
                        }
                        let count = |r: &feeds::Rules| format!("{} {}, {} {}, {} {}, {} {}", r.phishing_domains.len(), t.tx("domínios", "domains"), r.keywords.len(), t.tx("palavras", "words"), r.brands.len(), t.tx("marcas", "brands"), r.file_hashes.len(), t.tx("arquivos", "files"));
                        let text = format!("{}\n\n{} {}\n{} {}", t.tx("As regras novas tomam o lugar das atuais; elas não se somam. Para acrescentar, use Editar as atuais.", "The new rules take the place of the current ones; they do not add up. To add, use Edit the current ones."), t.tx("Agora:", "Now:"), count(&r), t.tx("Depois:", "After:"), count(&new));
                        let save = move || settings::save("security-rules", &new).map(|()| s).map_err(|e| e.to_string());
                        if r == feeds::Rules::default() {
                            self.go(ui.ctx(), save);
                        } else {
                            self.ask = Some(Ask { title: t.tx("Substituir as regras?", "Replace the rules?").into(), text, button: t.tx("Substituir", "Replace").into(), run: Box::new(save) });
                        }
                    }
                    Err(e) => self.msg = Some((false, format!("{} {e}", t.t("secx.community.badJson")))),
                }
            }
            if ui::button(ui, t.tx("Abrir arquivo...", "Open file..."), true).clicked() {
                if let Some(p) = rfd::FileDialog::new().add_filter("JSON", &["json"]).pick_file() {
                    match std::fs::metadata(&p).and_then(|m| if m.len() > 8 << 20 { Err(std::io::Error::other("> 8 MB")) } else { std::fs::read_to_string(&p) }) {
                        Ok(s) => self.rules_text = s,
                        Err(e) => self.msg = Some((false, e.to_string())),
                    }
                }
            }
            if r != feeds::Rules::default() && ui::button(ui, t.tx("Editar as atuais", "Edit the current ones"), true).clicked() {
                self.rules_text = serde_json::to_string_pretty(&r).unwrap_or_default();
            }
            if ui::button(ui, t.tx("Ver modelo", "Show template"), true).clicked() {
                self.rules_text = feeds::TEMPLATE.into();
            }
            if r != feeds::Rules::default() && ui::button(ui, t.t("secx.community.reset"), true).clicked() {
                let ok = t.t("secx.community.resetDone").to_string();
                self.ask = Some(Ask { title: t.t("secx.community.reset").into(), text: t.t("secx.community.resetConfirm").into(), button: t.t("secx.community.reset").into(), run: Box::new(move || settings::save("security-rules", &feeds::Rules::default()).map(|()| ok).map_err(|e| e.to_string())) });
            }
        });
    }
}

impl dh_core::Page for Page {
    fn open_tab(&mut self, t: &str) {
        self.tab = match t {
            "blocklists" | "lists" => Tab::Lists,
            "hardening" => Tab::Hardening,
            "processes" => Tab::Processes,
            "phishing" | "links" => Tab::Links,
            "network" => Tab::Network,
            "tracking" => Tab::Tracking,
            "custom" | "rules" => Tab::Rules,
            _ => Tab::Overview,
        };
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        if self.layers.is_none() && !self.layers_job.running() {
            self.layers_job.start(ui.ctx(), layers);
        }
        if let Some(r) = self.layers_job.poll() {
            self.layers = Some(r.unwrap_or_default());
        }
        if self.status.is_none() && !self.status_job.running() && matches!(self.tab, Tab::Overview | Tab::Hardening) {
            self.status_job.start(ui.ctx(), hardening::status);
        }
        if let Some(r) = self.status_job.poll() {
            self.status = Some(r.unwrap_or_else(|()| Err(String::new())));
            self.kept = hardening::snapshots().into_keys().collect();
        }
        if self.state.is_none() {
            self.state = Some(feeds::state());
        }
        if let Some(r) = self.work.poll() {
            let gone = matches!(&r, Ok(Ok(_))) || matches!(&r, Ok(Err(e)) if e == "closed");
            if let (Some(pid), true, Some(Ok(f))) = (self.ending.take(), gone, &mut self.found) {
                f.0.retain(|f| f.pid != pid);
            }
            self.msg = Some(match r {
                Ok(Ok(s)) => {
                    activity::add(t.t("nav.security"), &s);
                    (true, s)
                }
                Ok(Err(e)) => (false, match e.as_str() {
                    "closed" => t.tx("O programa já tinha fechado.", "The program had already closed.").into(),
                    "other-program" => t.tx("Este programa já fechou e outro usa o número dele agora. Faça a varredura de novo.", "This program has closed and another one uses its number now. Scan again.").into(),
                    "kill-denied" => t.tx("O Windows não deixou encerrar este programa. Abra o DarkHub como administrador; se já estiver, é um processo protegido.", "Windows did not let this program be closed. Open DarkHub as administrator; if it already is, this is a protected process.").into(),
                    e => crate::explain(t, e),
                }),
                Err(()) => (false, t.t("secx.err.generic").into()),
            });
            (self.layers, self.state, self.status, self.dns, self.rules) = (None, None, None, None, None);
        }
        ui::title(ui, t.t("secx.title"), t.t("secx.subtitle"));
        ui::tabs(ui, &mut self.tab, &[
            (Tab::Overview, t.t("secx.tab.overview")), (Tab::Lists, t.t("secx.tab.blocklists")), (Tab::Hardening, t.t("secx.tab.hardening")), (Tab::Processes, t.t("secx.tab.processes")), (Tab::Links, t.t("secx.tab.phishing")),
            (Tab::Network, t.t("secx.tab.network")), (Tab::Tracking, t.t("secx.tab.tracking")), (Tab::Rules, t.t("secx.tab.custom")),
        ]);
        if self.busy() {
            self.work.progress(ui, t.tx("Trabalhando...", "Working..."));
        }
        crate::message(ui, &self.msg);
        match self.tab {
            Tab::Overview => self.overview(ui, cx),
            Tab::Lists => self.lists(ui, t),
            Tab::Hardening => self.hardening(ui, t),
            Tab::Processes => self.processes(ui, t),
            Tab::Links => self.links(ui, t),
            Tab::Network => self.network(ui, t),
            Tab::Tracking => self.tracking(ui, t),
            Tab::Rules => self.rules(ui, t),
        }
        if let Some(a) = self.ask.take() {
            match ui::confirm(ui.ctx(), t, "sec-ask", &a.title, &a.text, &a.button) {
                None => self.ask = Some(a),
                Some(true) => {
                    self.ending = self.ask_pid.take();
                    self.go(ui.ctx(), a.run);
                }
                Some(false) => self.ask_pid = None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_and_blocking() {
        let (ok, bad) = domains("A.com\n\na.com\nhttp://x\n b.net ");
        assert_eq!((ok, bad), (vec!["a.com".to_string(), "b.net".into()], vec!["http://x".to_string()]));
        // only exact names count: "notdoubleclick.net" is another site
        let l = all_trackers(&["mine.com".into()]);
        assert!(l.contains(&"mine.com".to_string()) && !l.contains(&"facebook.com".to_string()));
        assert_eq!(blocked("0.0.0.0 notdoubleclick.net\n10.0.0.1 taboola.com\n", &l), 0);
        assert_eq!(blocked(&hosts::block_trackers("", &l).unwrap(), &l), l.len());
        assert_eq!(addresses::<Ipv4Addr>("1.1.1.1,8.8.8.8 x ::1"), ["1.1.1.1", "8.8.8.8"]);
        assert_eq!(addresses::<Ipv6Addr>("2620:fe::fe,1.1.1.1"), ["2620:fe::fe"]);
        for n in &l {
            assert!(feeds::domain(n).is_some(), "{n}");
        }
    }
    #[test]
    fn filter_dns_covers_ipv6_and_old_records_still_undo() {
        assert!(DNS.iter().all(|d| d.1.iter().all(|a| a.parse::<Ipv4Addr>().is_ok()) && d.2.iter().all(|a| a.parse::<Ipv6Addr>().is_ok())));
        // written by a version that only knew IPv4
        let mut old: Vec<Card> = serde_json::from_str(r#"[{"index":3,"guid":"{a}","name":"Ethernet","servers":["192.168.0.1"],"fixed":""}]"#).unwrap();
        assert_eq!(old[0].fixed6, None);
        let q = DNS[0];
        let mut now = Card { guid: "{a}".into(), servers: q.1.map(String::from).to_vec(), fixed: q.1.join(","), v6: true, servers6: vec!["fe80::1".into()], fixed6: Some("2001:db8::1".into()), ..Card::default() };
        assert!(!now.uses(q.1));
        keep(&mut old, std::slice::from_ref(&now));
        assert_eq!((old.len(), old[0].fixed.as_str(), old[0].fixed6.as_deref()), (1, "", Some("2001:db8::1")));
        now.servers6 = vec!["2620:FE:0::fe".into()];
        now.fixed6 = Some(q.2.join(","));
        assert!(now.uses(q.1) && !now.uses(DNS[1].1));
        keep(&mut old, &[now, Card { guid: "{b}".into(), ..Card::default() }]);
        assert_eq!((old.len(), old[0].fixed6.as_deref()), (2, Some("2001:db8::1")));
    }
    #[test]
    fn reads_dns_of_this_pc() {
        assert!(dns().unwrap().iter().all(|c| !c.guid.is_empty() && c.index > 0));
    }
}
