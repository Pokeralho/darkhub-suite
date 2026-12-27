//! Security score of the home page: five checks of the real state of Windows, what puts each one right, and the way back.
use crate::{Msg, hosts, realtime, security};
use dh_core::i18n::I18n;
use dh_core::nav::{self, Note};
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::work::Stream;
use dh_core::{activity, proc, settings, sys};
use dh_optimizer::{defender, engine::Val, win};
use eframe::egui::{self, Align, Color32, Layout, Rect, RichText, Ui, pos2, vec2};
use serde::{Deserialize, Serialize};
use windows::Win32::NetworkManagement::WindowsFirewall::{INetFwPolicy2, NET_FW_PROFILE2_DOMAIN, NET_FW_PROFILE2_PRIVATE, NET_FW_PROFILE2_PUBLIC, NetFwPolicy2};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
use windows::Win32::System::SecurityCenter::{IWSCProductList, WSC_SECURITY_PRODUCT_STATE_ON, WSC_SECURITY_PROVIDER, WSC_SECURITY_PROVIDER_ANTIVIRUS, WSC_SECURITY_PROVIDER_FIREWALL, WSCProductList};
use windows::core::Result as Com;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Item {
    Firewall,
    Antivirus,
    RealTime,
    Uac,
    Trackers,
}
/// With the points of each one.
pub const ITEMS: [(Item, u32); 5] = [(Item::Firewall, 25), (Item::Antivirus, 30), (Item::RealTime, 25), (Item::Uac, 15), (Item::Trackers, 5)];

impl Item {
    fn icon(self) -> &'static str {
        match self {
            Self::Firewall => "Shield",
            Self::Antivirus => "ShieldCheck",
            Self::RealTime => "Eye",
            Self::Uac => "Lock",
            Self::Trackers => "EyeOff",
        }
    }
    /// The name, and how it goes inside a sentence.
    fn words(self, t: &I18n) -> (&'static str, &'static str) {
        match self {
            Self::Firewall => ("Firewall", "firewall"),
            Self::Antivirus => (t.tx("Antivírus", "Antivirus"), t.tx("antivírus", "antivirus")),
            Self::RealTime => (t.tx("Proteção em tempo real", "Real-time protection"), t.tx("tempo real", "real time")),
            Self::Uac => (t.tx("Controle de conta", "Account control"), t.tx("controle de conta", "account control")),
            Self::Trackers => (t.tx("Bloqueio de rastreadores", "Tracker blocking"), t.tx("rastreadores", "trackers")),
        }
    }
}

/// What Windows says. `None`: it did not answer, and that is not counted as a risk.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default)]
pub struct Read {
    /// On in domain, private and public networks.
    firewall: Option<[bool; 3]>,
    /// The firewall of another program is on.
    other_firewall: bool,
    /// The programs Windows knows, and whether each one checks files as they open.
    antivirus: Option<Vec<(String, bool)>>,
    uac: Option<u32>,
    trackers: Option<bool>,
    /// Defender is here with its services switched off.
    off: bool,
    /// It was switched on again and starts with Windows.
    waits: bool,
}

/// COM on this thread while `f` runs.
fn com<T>(f: impl FnOnce() -> Com<T>) -> Com<T> {
    // SAFETY: undone on the same thread, after everything `f` made was dropped
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    let r = f();
    unsafe { CoUninitialize() };
    r
}

/// The programs of one kind registered with Windows, and whether each one is on.
fn products(kind: WSC_SECURITY_PROVIDER) -> Com<Vec<(String, bool)>> {
    unsafe {
        let l: IWSCProductList = CoCreateInstance(&WSCProductList, None, CLSCTX_INPROC_SERVER)?;
        l.Initialize(kind)?;
        (0..l.Count()?).map(|i| {
            let p = l.get_Item(i as u32)?;
            Ok((p.ProductName()?.to_string(), p.ProductState()? == WSC_SECURITY_PRODUCT_STATE_ON))
        }).collect()
    }
}

const NETWORKS: [windows::Win32::NetworkManagement::WindowsFirewall::NET_FW_PROFILE_TYPE2; 3] = [NET_FW_PROFILE2_DOMAIN, NET_FW_PROFILE2_PRIVATE, NET_FW_PROFILE2_PUBLIC];

/// The firewall of Windows; with `to`, changed first.
fn firewall(to: Option<[bool; 3]>) -> Com<[bool; 3]> {
    com(|| unsafe {
        let p: INetFwPolicy2 = CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER)?;
        for (n, on) in NETWORKS.into_iter().zip(to.into_iter().flatten()) {
            if p.get_FirewallEnabled(n)?.as_bool() != on {
                p.put_FirewallEnabled(n, on.into())?;
            }
        }
        let on = |n| p.get_FirewallEnabled(n).map(|b| b.as_bool());
        Ok([on(NETWORKS[0])?, on(NETWORKS[1])?, on(NETWORKS[2])?])
    })
}

const UAC: &str = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System";

/// No other company's antivirus among them.
fn only_defender(l: &[(String, bool)]) -> bool {
    l.iter().all(|a| a.0.contains("Defender"))
}

impl Read {
    /// Some 50 ms.
    fn now() -> Self {
        let runs = realtime::defender();
        let mut antivirus = com(|| products(WSC_SECURITY_PROVIDER_ANTIVIRUS)).ok();
        // Security Center may be stopped, or not know yet (also of a pause that has just ended): Defender itself says how it is
        if runs == Some(true) && antivirus.as_ref().is_none_or(|l| only_defender(l)) {
            let set = |key: &str| dh_optimizer::win::dword(key, "DisableRealtimeMonitoring") == Some(1);
            let paused = set(r"HKLM\SOFTWARE\Microsoft\Windows Defender\Real-Time Protection") || set(r"HKLM\SOFTWARE\Policies\Microsoft\Windows Defender\Real-Time Protection");
            antivirus = Some(vec![("Microsoft Defender".into(), !paused)]);
        }
        let off = defender::off();
        let r = Self {
            firewall: firewall(None).ok(),
            other_firewall: com(|| products(WSC_SECURITY_PROVIDER_FIREWALL)).is_ok_and(|l| l.iter().any(|p| p.1)),
            antivirus,
            uac: dh_optimizer::win::dword(UAC, "EnableLUA"),
            trackers: hosts::read().ok().map(|h| hosts::tracking(&h)),
            off,
            waits: !off && runs == Some(false) && defender::restored(),
        };
        if matches!(win::read_piece("service:wscsvc"), Ok(Some(Val::Text(s))) if s.starts_with('2') && s.ends_with("stop")) { r.early() } else { r }
    }
    /// Security Center comes some minutes after Windows. Until then nobody knows the antivirus and the firewall of other companies:
    /// that these are missing is no answer.
    fn early(self) -> Self {
        Self { antivirus: self.antivirus.filter(|l| !l.is_empty()), firewall: self.firewall.filter(|f| *f != [false; 3]), ..self }
    }

    pub fn ok(&self, i: Item) -> Option<bool> {
        match i {
            // another firewall switches the one of Windows off in all of them
            Item::Firewall => self.firewall.map(|f| f == [true; 3] || self.other_firewall && f == [false; 3]),
            Item::Antivirus => self.antivirus.as_ref().map(|l| !l.is_empty()),
            Item::RealTime => self.antivirus.as_ref().map(|l| l.iter().any(|a| a.1)),
            Item::Uac => self.uac.map(|v| v == 1),
            Item::Trackers => self.trackers,
        }
    }

    fn names(&self) -> String {
        let l: Vec<&str> = self.antivirus.iter().flatten().map(|a| &*a.0).collect();
        l.join(", ")
    }

    /// Only another antivirus is here, and it is paused: DarkHub cannot switch it on.
    fn others(&self) -> bool {
        self.antivirus.as_ref().is_some_and(|l| !l.is_empty() && !l.iter().any(|a| a.0.contains("Defender")))
    }

    /// How this item is, in one line.
    fn why(&self, t: &I18n, i: Item) -> String {
        let Some(ok) = self.ok(i) else { return t.tx("O Windows não respondeu", "Windows did not answer").into() };
        match (i, ok) {
            (Item::Firewall, true) if self.firewall == Some([true; 3]) => t.tx("Ligado em todas as redes", "On in every network").into(),
            (Item::Firewall, true) => t.tx("Outro firewall protege este PC", "Another firewall protects this PC").into(),
            (Item::Firewall, false) => {
                let names = [t.tx("de domínio", "domain"), t.tx("particulares", "private"), t.tx("públicas", "public")];
                let off: Vec<&str> = names.into_iter().zip(self.firewall.unwrap_or_default()).filter(|n| !n.1).map(|n| n.0).collect();
                match off.len() {
                    3 => t.tx("Desligado em todas as redes", "Off in every network").into(),
                    _ => format!("{} {}{}", t.tx("Desligado nas redes", "Off in"), off.join(t.tx(" e ", " and ")), t.tx("", " networks")),
                }
            }
            (Item::Antivirus, true) => self.names(),
            (Item::Antivirus, false) if self.off => t.tx("O Defender está neste Windows, com os serviços desligados", "Defender is in this Windows, with its services switched off").into(),
            (Item::Antivirus, false) if self.waits => t.tx("O Defender volta quando o PC reiniciar", "Defender is back when the PC restarts").into(),
            (Item::Antivirus, false) => t.tx("O Windows não encontrou nenhum", "Windows found none").into(),
            (Item::RealTime, true) => t.tx("Os arquivos são verificados ao abrir", "Files are checked as they open").into(),
            (Item::RealTime, false) if self.ok(Item::Antivirus) == Some(false) => t.tx("Volta junto com o antivírus", "Comes back with the antivirus").into(),
            (Item::RealTime, false) => format!("{} {}", self.names(), t.tx("está em pausa", "is paused")),
            (Item::Uac, true) => t.tx("O Windows pergunta antes de um programa mudar o sistema", "Windows asks before a program changes the system").into(),
            (Item::Uac, false) => t.tx("Qualquer programa vira administrador sem perguntar", "Any program becomes administrator without asking").into(),
            (Item::Trackers, true) => t.tx("Endereços que seguem você entre os sites estão bloqueados", "Addresses that follow you between sites are blocked").into(),
            (Item::Trackers, false) => t.tx("Os sites podem seguir você por endereços conhecidos", "Sites can follow you through well-known addresses").into(),
        }
    }
}

/// What `fix` changed and what the person accepted, in the data folder.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
struct Kept {
    /// Left out of the score.
    accepted: Vec<Item>,
    firewall: Option<[bool; 3]>,
    /// It was paused, and only that: with services or policies in the way too, the antivirus has the record.
    realtime: bool,
    uac: Option<u32>,
    trackers: bool,
}
const KEPT: &str = "score";
/// `fix`, `undo` and `accept` one after the other: each one reads the file, changes it and writes it.
static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn keep(change: impl FnOnce(&mut Kept)) -> Result<(), String> {
    let mut k: Kept = settings::load(KEPT);
    change(&mut k);
    settings::save(KEPT, &k).map_err(|e| e.to_string())
}

fn set_firewall(to: [bool; 3]) -> Result<(), String> {
    // a policy of the company may be stronger
    if firewall(Some(to)).map_err(|e| e.message())? == to { Ok(()) } else { Err("not-effective".into()) }
}

fn set_uac(v: u32) -> Result<(), String> {
    dh_optimizer::win::set_dword(UAC, "EnableLUA", v)
}

/// Puts one item right. What was there is recorded first; of two times, the first one counts. True: from the next restart on.
fn fix(i: Item) -> Result<bool, String> {
    let _one = ONE.lock();
    match i {
        Item::Firewall => {
            let was = firewall(None).map_err(|e| e.message())?;
            let old = settings::load::<Kept>(KEPT).firewall;
            keep(|k| k.firewall = old.or(Some(was)))?;
            set_firewall([true; 3]).or_else(|e| {
                set_firewall(was)?;
                keep(|k| k.firewall = old)?;
                Err(e)
            })?;
            Ok(false)
        }
        Item::Antivirus => defender::restore(),
        Item::RealTime => {
            let r = defender::restore()?;
            keep(|k| k.realtime = !defender::restored())?;
            Ok(r)
        }
        Item::Uac => {
            let was = dh_optimizer::win::dword(UAC, "EnableLUA").ok_or("")?;
            keep(|k| k.uac = k.uac.or(Some(was)))?;
            set_uac(1)?;
            Ok(true)
        }
        Item::Trackers => {
            keep(|k| k.trackers = true)?;
            let names = security::all_trackers(&security::custom_trackers());
            hosts::change(|h| hosts::block_trackers(&h.text, &names))?;
            Ok(false)
        }
    }
}

/// Is there something to put back?
fn undoable(k: &Kept, i: Item) -> bool {
    match i {
        Item::Firewall => k.firewall.is_some(),
        Item::Antivirus => defender::restored(),
        Item::RealTime => k.realtime && !defender::restored(),
        Item::Uac => k.uac.is_some(),
        Item::Trackers => k.trackers,
    }
}

/// The item as it was before `fix`. True: from the next restart on.
fn undo(i: Item) -> Result<bool, String> {
    let _one = ONE.lock();
    let k: Kept = settings::load(KEPT);
    match i {
        Item::Firewall => {
            set_firewall(k.firewall.ok_or("no-snapshot")?)?;
            keep(|k| k.firewall = None)?;
        }
        Item::Antivirus => defender::undo()?,
        Item::RealTime => {
            defender::pause()?;
            keep(|k| k.realtime = false)?;
        }
        Item::Uac => {
            set_uac(k.uac.ok_or("no-snapshot")?)?;
            keep(|k| k.uac = None)?;
        }
        Item::Trackers => {
            hosts::change(|h| hosts::strip(&h.text, hosts::TRACK))?;
            keep(|k| k.trackers = false)?;
        }
    }
    Ok(matches!(i, Item::Antivirus | Item::Uac))
}

/// (points, points that count). What was not read, or was accepted, does not count.
fn points(r: &Read, accepted: &[Item]) -> (u32, u32) {
    let l = || ITEMS.iter().filter(|(i, _)| !accepted.contains(i));
    let of = |want: fn(Option<bool>) -> bool| l().filter(|(i, _)| want(r.ok(*i))).map(|i| i.1).sum();
    (of(|ok| ok == Some(true)), of(|ok| ok.is_some()))
}

/// "40 de 100: firewall 25 + controle de conta 15."
fn sum(t: &I18n, r: &Read, accepted: &[Item]) -> String {
    let (have, count) = points(r, accepted);
    let l: Vec<String> = ITEMS.iter().filter(|(i, _)| !accepted.contains(i) && r.ok(*i) == Some(true)).map(|(i, n)| format!("{} {n}", i.words(t).1)).collect();
    let tail = match l.len() {
        0 => t.tx("nada desta lista está ligado", "nothing on this list is on").into(),
        n if n > 1 && have == count => t.tx("tudo o que conta está ligado", "all that counts is on").into(),
        _ => l.join(" + "),
    };
    format!("{have} {} {count}: {tail}.", t.tx("de", "of"))
}

#[derive(Clone)]
struct Known {
    read: Read,
    kept: Kept,
    undo: Vec<Item>,
}
impl Known {
    fn new(read: Read) -> Self {
        let kept = settings::load(KEPT);
        Self { undo: ITEMS.iter().map(|i| i.0).filter(|i| undoable(&kept, *i)).collect(), kept, read }
    }
    /// What is off and was not accepted.
    fn open(&self) -> Vec<Item> {
        ITEMS.iter().map(|i| i.0).filter(|i| !self.kept.accepted.contains(i) && self.read.ok(*i) == Some(false) && !self.goes_along(*i)).collect()
    }
    /// Without an antivirus nothing works in real time either: that is one thing to decide, not two.
    fn goes_along(&self, i: Item) -> bool {
        i == Item::RealTime && self.read.ok(Item::Antivirus) == Some(false)
    }
    /// Is the PC at risk? Not by the trackers alone: blocking them is worth its points, but no warning.
    fn risk(&self) -> bool {
        self.open().iter().any(|i| *i != Item::Trackers)
    }
    /// The home page says it too, until it is solved or accepted.
    fn tell(&self) {
        let n = self.open().len();
        if !self.risk() {
            return nav::unnote("security");
        }
        nav::note(Note { id: "security", icon: "Shield", text: [format!("Segurança do PC: {n} para resolver"), format!("Security of the PC: {n} to fix")], page: "home", tab: "security".into(), bad: false });
    }
    /// The colour of the whole: amber exactly when it is among the warnings.
    fn tint(&self) -> Color32 {
        if points(&self.read, &self.kept.accepted).1 == 0 { P.muted } else if self.risk() { P.warn } else { P.ok }
    }
}
const SAVED: &str = "cache/score";

/// The card and the window of the score.
#[derive(Default)]
pub struct Score {
    known: Option<Known>,
    job: Stream<Known>,
    /// The item being changed.
    doing: Option<Item>,
    act: Job<Result<bool, String>>,
    msg: Msg,
    shown: bool,
}

/// Asks Windows and leaves the answer for the home page.
fn look() -> Known {
    let read = Read::now();
    let _ = settings::save(SAVED, &read); // without it the next start shows it a moment later
    let _one = ONE.lock(); // what was accepted a moment ago is in it
    let k = Known::new(read);
    k.tell();
    k
}
/// After the start of the app: until Security Center answers, or for some minutes.
pub fn wait() {
    for _ in 0..5 {
        if look().read.antivirus.is_some() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}

impl Score {
    /// Asks Windows, with the last answer on screen meanwhile.
    pub fn read(&mut self, ctx: &egui::Context) {
        self.read_after(ctx, || ());
    }
    fn read_after(&mut self, ctx: &egui::Context, change: impl FnOnce() + Send + 'static) {
        let first = self.known.is_none();
        self.job.start(ctx, move |out| {
            change();
            if first && let Some(read) = settings::load::<Option<Read>>(SAVED) {
                out.send(Known::new(read));
            }
            out.send(look());
        });
    }

    pub fn poll(&mut self, ctx: &egui::Context, t: &I18n) {
        if let Some(k) = self.job.poll().pop() {
            self.known = Some(k);
        }
        if let Some(r) = self.act.poll() {
            self.doing = None;
            self.msg = Some(match r.unwrap_or_else(|()| Err(String::new())) {
                Ok(false) => (true, t.tx("Pronto. Já está valendo.", "Done. It already applies.").into()),
                Ok(true) => (true, t.tx("Pronto. Vale depois de reiniciar o PC.", "Done. It applies after the PC restarts.").into()),
                Err(e) => (false, explain(t, &e)),
            });
            self.read(ctx);
        }
    }

    /// The window with every item.
    pub fn open(&mut self) {
        (self.shown, self.msg) = (true, None);
    }

    /// The card; `tall` with the 92 points of its upper part.
    pub fn card(&mut self, ui: &mut Ui, t: &I18n, tall: f32) {
        let k = self.known.clone();
        let (have, count) = k.as_ref().map_or((0, 0), |k| points(&k.read, &k.kept.accepted));
        let value = (count > 0).then(|| have as f32 / count as f32);
        let (tint, open) = k.as_ref().map_or((P.muted, vec![]), |k| (k.tint(), k.open()));
        // the person accepted something that is off: "all on" would not be true
        let accepted = k.as_ref().is_some_and(|k| k.kept.accepted.iter().any(|i| k.read.ok(*i) != Some(true)));
        let line = match open.len() {
            _ if k.is_none() => t.tx("Lendo", "Reading").to_string(),
            _ if value.is_none() => t.tx("Sem resposta", "No answer").into(),
            0 if accepted => t.tx("Como você escolheu", "As you chose").into(),
            0 => t.tx("Tudo ligado", "All on").into(),
            1 => t.tx("1 para resolver", "1 to fix").into(),
            n => format!("{n} {}", t.tx("para resolver", "to fix")),
        };
        let first = open.first().map(|i| match i {
            Item::Antivirus => t.tx("sem antivírus", "no antivirus"),
            i => i.words(t).1,
        });
        let text = value.map_or("--".into(), |v| format!("{:.0}", v * 100.0));
        let d = ui::Dial { icon: "Shield", tint, name: t.tx("Segurança", "Security"), value, alarm: false, text: &text, line: &line, detail: first.unwrap_or("") };
        let r = ui::dial_tall(ui, &d, tall - 92.0, |ui, r, _| {
            if let Some(k) = &k {
                segments(ui, r, k);
            }
        });
        let r = if let Some(k) = &k { r.on_hover_text(sum(t, &k.read, &k.kept.accepted)) } else { r };
        if r.clicked() {
            self.open();
            self.read(ui.ctx());
        }
    }

    fn start(&mut self, ctx: &egui::Context, t: &I18n, i: Item, right: bool) {
        (self.doing, self.msg) = (Some(i), None);
        let (name, said) = (i.words(t).0, if right { t.tx("Resolvido", "Fixed") } else { t.tx("Voltou a ser como era", "Back as it was") });
        self.act.start(ctx, move || {
            let _busy = proc::Busy::new("uma mudança de segurança", "a security change");
            let r = if right { fix(i) } else { undo(i) };
            if r.is_ok() {
                activity::add("security", name, said);
            }
            r
        });
    }

    pub fn window(&mut self, ui: &Ui, t: &I18n) {
        if !self.shown {
            return;
        }
        let ctx = ui.ctx().clone();
        // back from the windows of Windows
        if ctx.input(|i| i.events.contains(&egui::Event::WindowFocused(true))) && !self.act.running() {
            self.read(&ctx);
        }
        let m = ui::modal(&ctx, egui::Id::unique("score")).show(&ctx, |ui| {
            ui.set_width(620.0);
            let k = self.known.clone();
            let (have, count) = k.as_ref().map_or((0, 0), |k| points(&k.read, &k.kept.accepted));
            let value = (count > 0).then(|| have as f32 / count as f32);
            let tint = k.as_ref().map_or(P.muted, Known::tint);
            let mut close = false;
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 76.0), Layout::left_to_right(Align::Center), |ui| {
                ui::at_right(ui, |ui| {
                    close = ui::icon_button(ui, "X", t.tx("Fechar", "Close")).clicked();
                    if ui::again(ui, t, self.job.running()) && !self.act.running() {
                        self.read(&ctx);
                    }
                });
                ui::ring(ui, 76.0, value, tint, t.tx("Segurança", "Security"), &value.map_or("--".into(), |v| format!("{:.0}", v * 100.0)));
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.add_space(14.0);
                    ui.label(RichText::new(t.tx("Segurança do PC", "Security of the PC")).font(theme::display(19.0)).color(P.strong));
                    if let Some(k) = &k {
                        ui.add(egui::Label::new(RichText::new(sum(t, &k.read, &k.kept.accepted)).size(12.5).color(P.muted)).wrap());
                    }
                });
            });
            ui.add_space(8.0);
            for (i, n) in ITEMS {
                match &k {
                    Some(k) => self.line(ui, t, k, i, n),
                    None => drop(ui::skeleton(ui, vec2(ui.available_width(), 50.0))),
                }
            }
            if let Some((ok, s)) = &self.msg {
                ui::notice(ui, if *ok { P.ok } else { P.bad }, s);
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui::act(ui, "Shield", t.t("dashboard.sec.open"), true).clicked() && !sys::open_settings("windowsdefender:") {
                    self.msg = Some((false, t.tx("O aplicativo Segurança do Windows não está neste PC.", "The Windows Security app is not on this PC.").into()));
                }
                if k.as_ref().is_some_and(|k| !k.open().is_empty()) {
                    ui.add_space(8.0);
                    ui::icon(ui, "EyeOff", 15.0, P.muted);
                    ui::help(ui, t.tx("tira um item da nota e dos avisos", "takes an item out of the score and the warnings"));
                }
            });
            close
        });
        if m.inner || m.should_close() {
            self.shown = false;
        }
    }

    /// One item: how it is, its points, and what can be done.
    fn line(&mut self, ui: &mut Ui, t: &I18n, k: &Known, i: Item, n: u32) {
        let name = i.words(t).0;
        let (ok, out) = (k.read.ok(i), k.kept.accepted.contains(&i));
        let tint = color(ok, out);
        ui.push_id(n, |ui| ui.allocate_ui_with_layout(vec2(ui.available_width(), 50.0), Layout::left_to_right(Align::Center), |ui| {
            let line = ui.max_rect();
            ui.painter().line_segment([line.left_top(), line.right_top()], egui::Stroke::new(1.0, P.line));
            ui::at_right(ui, |ui| {
                // the same place on every line, so that the points stand in a column
                ui.allocate_ui_with_layout(vec2(118.0, 34.0), Layout::right_to_left(Align::Center), |ui| {
                    ui.set_min_width(118.0);
                    self.action(ui, t, k, i);
                });
                if (ok == Some(false) || out) && !k.goes_along(i) {
                    let (eye, says) = if out { ("Eye", t.tx("Contar de novo na nota", "Count it in the score again")) } else { ("EyeOff", t.tx("Assim está bom: deixar fora da nota", "Fine as it is: leave it out of the score")) };
                    let r = ui::icon_button(ui, eye, says);
                    r.ctx.accesskit_node_builder(r.id, |n| n.set_label(format!("{says}: {name}")));
                    if r.clicked() && let Some(k) = &mut self.known {
                        let mine: Vec<Item> = ITEMS.iter().map(|x| x.0).filter(|x| *x == i || i == Item::Antivirus && k.goes_along(*x)).collect();
                        let change = move |k: &mut Kept| {
                            k.accepted.retain(|x| !mine.contains(x));
                            k.accepted.extend(mine.iter().filter(|_| !out));
                        };
                        change(&mut k.kept);
                        self.read_after(ui.ctx(), move || {
                            let _one = ONE.lock();
                            let _ = keep(change); // it failed: the next answer shows it as it was
                        });
                    }
                }
                let text = match ok {
                    _ if out => t.tx("fora da nota", "left out").into(),
                    Some(true) => format!("{n} {}", t.tx("pontos", "points")),
                    Some(false) => format!("0 {} {n}", t.tx("de", "of")),
                    None => t.tx("sem leitura", "not read").into(),
                };
                ui::badge(ui, &text, tint);
            });
            ui::glyph(ui, i.icon(), tint, 34.0);
            ui.add_space(4.0);
            ui::lines(ui, name, &k.read.why(t, i));
        }));
    }

    fn action(&mut self, ui: &mut Ui, t: &I18n, k: &Known, i: Item) {
        if self.doing == Some(i) {
            return drop(ui::spinner(ui));
        }
        let free = !self.act.running();
        // one of these on every line: the screen reader says which
        let button = |ui: &mut Ui, icon: &'static str, text: &str, tip: &str| {
            let r = ui::act(ui, icon, text, free);
            r.ctx.accesskit_node_builder(r.id, |n| n.set_label(format!("{text}: {}", i.words(t).0)));
            r.on_hover_text(tip).clicked()
        };
        // what was put right on purpose can go back, also while it waits for a restart
        let back = k.undo.contains(&i) && (k.read.ok(i) == Some(true) || i == Item::Antivirus && k.read.waits);
        if back {
            if button(ui, "Undo2", t.tx("Desfazer", "Undo"), t.tx("Volta a ser como era antes do DarkHub", "Back to how it was before DarkHub")) {
                self.start(ui.ctx(), t, i, false);
            }
            return;
        }
        if k.read.ok(i) != Some(false) || k.goes_along(i) {
            return;
        }
        let ours = match i {
            Item::Antivirus => k.read.off,
            Item::RealTime => !k.read.others(),
            _ => true,
        };
        if !ours {
            // another program, or no Defender at all: only the person can do it
            if button(ui, "Eye", t.tx("Ver", "See"), t.t("dashboard.sec.open")) {
                sys::open_settings("windowsdefender:");
            }
            return;
        }
        let tip = match i {
            Item::Antivirus => t.tx("Liga de novo os serviços do Microsoft Defender e tira as políticas que o seguram. Começa depois de reiniciar, e dá para desfazer.", "Switches the services of Microsoft Defender on again and takes out the policies that hold it. It starts after a restart, and can be undone."),
            Item::RealTime => t.tx("Liga de novo a verificação do Microsoft Defender. Dá para desfazer.", "Switches the checks of Microsoft Defender on again. It can be undone."),
            Item::Uac => t.tx("Começa depois de reiniciar, e dá para desfazer.", "It starts after a restart, and can be undone."),
            Item::Trackers => t.tx("Acrescenta esses endereços ao arquivo hosts. Os sites continuam abrindo, e dá para desfazer.", "Adds these addresses to the hosts file. The sites keep opening, and it can be undone."),
            Item::Firewall => t.tx("Liga o Firewall do Windows em todas as redes. Dá para desfazer.", "Switches Windows Firewall on in every network. It can be undone."),
        };
        if button(ui, "Wrench", t.tx("Resolver", "Fix"), tip) {
            self.start(ui.ctx(), t, i, true);
        }
    }
}

fn color(ok: Option<bool>, out: bool) -> Color32 {
    match ok {
        _ if out => P.muted,
        Some(true) => P.ok,
        Some(false) => P.warn,
        None => P.muted,
    }
}

/// The five items as pieces of one bar, each as long as its points, with its icon over it.
fn segments(ui: &Ui, r: Rect, k: &Known) {
    const GAP: f32 = 4.0;
    let all = r.width() - GAP * (ITEMS.len() - 1) as f32;
    let least = 18.0; // room for the icon of the smallest
    let small: f32 = ITEMS.iter().map(|i| i.1 as f32 / 100.0 * all).filter(|w| *w < least).sum();
    let few = ITEMS.iter().filter(|i| (i.1 as f32 / 100.0 * all) < least).count() as f32;
    let mut x = r.left();
    for (i, n) in ITEMS {
        let w = n as f32 / 100.0 * all;
        let w = if w < least { least } else { w * (all - few * least) / (all - small) };
        let (ok, out) = (k.read.ok(i), k.kept.accepted.contains(&i));
        let c = color(ok, out);
        let bar = Rect::from_min_size(pos2(x, r.bottom() - 9.0), vec2(w, 5.0));
        ui.painter().rect_filled(bar, 2.5, if ok == Some(true) { c } else { P.line });
        if ok == Some(false) && !out {
            ui.painter().rect_stroke(bar, 2.5, egui::Stroke::new(1.0, c.gamma_multiply(0.7)), egui::StrokeKind::Inside);
        }
        ui::icon_at(ui, i.icon(), pos2(bar.center().x, bar.top() - 14.0), 15.0, c);
        x += w + GAP;
    }
}

fn explain(t: &I18n, e: &str) -> String {
    match e {
        "tamper" => t.tx("A Proteção contra Violações do Defender está ligada. Desligue-a na Segurança do Windows e desfaça de novo.", "Defender's Tamper Protection is on. Turn it off in Windows Security and undo again.").into(),
        "Defender is not in this Windows" => t.tx("O Microsoft Defender não está neste Windows. Instale um antivírus.", "Microsoft Defender is not in this Windows. Install an antivirus.").into(),
        "Defender still says it is off" => t.tx("O Defender diz que continua desligado. Reinicie o PC e atualize esta lista.", "Defender says it is still off. Restart the PC and refresh this list.").into(),
        e => crate::explain(t, e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;

    /// A PC with Defender switched off by its image.
    fn image() -> Read {
        Read { firewall: Some([true; 3]), antivirus: Some(vec![]), uac: Some(1), trackers: Some(false), off: true, ..Default::default() }
    }
    fn with(l: &[(&str, bool)]) -> Read {
        Read { antivirus: Some(l.iter().map(|a| (a.0.into(), a.1)).collect()), ..image() }
    }

    #[test]
    fn the_points_and_where_they_come_from() {
        let (pt, en) = (I18n::new(Lang::Pt), I18n::new(Lang::En));
        assert_eq!(ITEMS.iter().map(|i| i.1).sum::<u32>(), 100);
        assert_eq!(points(&image(), &[]), (40, 100));
        assert_eq!(sum(&pt, &image(), &[]), "40 de 100: firewall 25 + controle de conta 15.");
        assert_eq!(sum(&en, &with(&[("X", true)]), &[]), "95 of 100: firewall 25 + antivirus 30 + real time 25 + account control 15.");
        // accepted: neither for nor against
        let mine = [Item::Antivirus, Item::RealTime, Item::Trackers];
        assert_eq!(points(&image(), &mine), (40, 40));
        assert_eq!(sum(&pt, &image(), &mine), "40 de 40: tudo o que conta está ligado.");
        // not read: the same
        assert_eq!(points(&Read { firewall: None, ..image() }, &[]), (15, 75));
        assert_eq!(points(&Read::default(), &[]), (0, 0));
        assert_eq!(sum(&pt, &Read { uac: Some(0), firewall: Some([false; 3]), ..image() }, &[]), "0 de 100: nada desta lista está ligado.");
    }

    #[test]
    fn warns_of_real_risks_until_they_are_accepted() {
        let known = |read: Read, accepted: &[Item]| Known { read, kept: Kept { accepted: accepted.into(), ..Default::default() }, undo: vec![] };
        let k = known(image(), &[]);
        assert_eq!((k.open(), k.risk(), k.tint()), (vec![Item::Antivirus, Item::Trackers], true, P.warn));
        let k = known(image(), &[Item::Antivirus]);
        assert_eq!((k.open(), k.risk(), k.tint()), (vec![Item::Trackers], false, P.ok));
        // Security Center was not there yet
        let k = known(Read { firewall: Some([false; 3]), ..image() }.early(), &[]);
        assert_eq!((k.open(), k.risk(), points(&k.read, &[])), (vec![Item::Trackers], false, (15, 20)));
        // an antivirus that is there and paused is a thing of its own
        let k = known(with(&[("Avast", false)]), &[]);
        assert_eq!((k.open(), k.risk()), (vec![Item::RealTime, Item::Trackers], true));
        assert_eq!(known(Read::default(), &[]).tint(), P.muted, "nothing answered");
    }

    #[test]
    fn each_item_goes_by_what_windows_says() {
        let r = with(&[("Avast", false), ("Microsoft Defender", true)]);
        assert_eq!((r.ok(Item::Antivirus), r.ok(Item::RealTime), r.others()), (Some(true), Some(true), false));
        let r = with(&[("Avast", false)]);
        assert_eq!((r.ok(Item::Antivirus), r.ok(Item::RealTime), r.others()), (Some(true), Some(false), true));
        let f = |on, other| Read { firewall: Some(on), other_firewall: other, ..image() }.ok(Item::Firewall);
        assert_eq!(f([true, true, false], false), Some(false));
        assert_eq!(f([false; 3], true), Some(true), "another one took its place");
        assert_eq!(f([true, true, false], true), Some(false));
        assert_eq!(Read::default().ok(Item::Uac), None);
    }

    #[test]
    fn says_why() {
        let t = I18n::new(Lang::Pt);
        assert_eq!(Read { firewall: Some([true, false, false]), ..image() }.why(&t, Item::Firewall), "Desligado nas redes particulares e públicas");
        assert_eq!(with(&[("Avast", false)]).why(&t, Item::RealTime), "Avast está em pausa");
        assert!(image().why(&t, Item::Antivirus).contains("serviços desligados"));
        for (i, _) in ITEMS {
            assert!(!Read::default().why(&t, i).is_empty() && !image().why(&t, i).is_empty());
        }
    }

    #[test]
    fn what_was_kept_survives_an_older_file() {
        let k = Kept { accepted: vec![Item::RealTime], firewall: Some([true, false, true]), realtime: true, uac: Some(0), trackers: true };
        assert_eq!(serde_json::from_str::<Kept>(&serde_json::to_string(&k).unwrap()).unwrap(), k);
        assert_eq!(serde_json::from_str::<Kept>("{}").unwrap(), Kept::default());
        assert!(undoable(&k, Item::Firewall) && undoable(&k, Item::Uac) && undoable(&k, Item::Trackers) && !undoable(&Kept::default(), Item::Uac));
    }

    /// Only reads.
    #[test]
    fn reads_this_pc() {
        let t = std::time::Instant::now();
        let r = Read::now();
        println!("{:?} {r:?}", t.elapsed());
        assert!(r.uac.is_some() && r.trackers.is_some());
    }

    #[test]
    fn firewall_agrees_with_netsh() {
        let mut c = proc::hidden("netsh.exe");
        c.args(["advfirewall", "show", "allprofiles", "state"]);
        let out = proc::output(c, std::time::Duration::from_secs(20)).unwrap().to_uppercase();
        let on = out.lines().filter(|l| l.trim_end().ends_with(" ON") || l.trim_end().ends_with(" LIGADO") || l.trim_end().ends_with(" ATIVADO")).count();
        assert_eq!(firewall(None).unwrap().iter().filter(|x| **x).count(), on, "{out}");
    }

    #[test]
    fn who_answers_for_the_antivirus() {
        let l = |n: &[&str]| n.iter().map(|n| (n.to_string(), false)).collect::<Vec<_>>();
        assert!(only_defender(&[]) && only_defender(&l(&["Microsoft Defender Antivírus"])) && only_defender(&l(&["Windows Defender"])));
        assert!(!only_defender(&l(&["Avast Antivirus", "Microsoft Defender Antivirus"])));
    }

    /// Firewall, UAC and trackers, there and back. Defender has its own test, which needs restarts.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_fix_and_undo() {
        sys::only_in_vm();
        set_firewall([true, false, false]).unwrap();
        set_uac(0).unwrap();
        for i in [Item::Firewall, Item::Uac, Item::Trackers] {
            let before = Read::now();
            assert_eq!(before.ok(i), Some(false), "{i:?}");
            fix(i).unwrap();
            fix(i).unwrap(); // twice: the first state is the one that counts
            assert_eq!(Read::now().ok(i), Some(true), "{i:?}");
            undo(i).unwrap();
            assert_eq!(Read::now(), before, "{i:?}");
            assert!(!undoable(&settings::load(KEPT), i));
        }
        set_uac(1).unwrap();
        set_firewall([true; 3]).unwrap();
    }

    /// Defender paused by hand, put right and paused again. The machine needs Defender running with its Tamper Protection off.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_realtime_there_and_back() {
        sys::only_in_vm();
        keep(|k| k.realtime = false).unwrap();
        defender::pause().unwrap();
        assert_eq!(Read::now().ok(Item::RealTime), Some(false));
        assert!(!fix(Item::RealTime).unwrap());
        assert_eq!(Read::now().ok(Item::RealTime), Some(true));
        assert!(undoable(&settings::load(KEPT), Item::RealTime));
        undo(Item::RealTime).unwrap();
        assert_eq!(Read::now().ok(Item::RealTime), Some(false));
        assert!(!undoable(&settings::load(KEPT), Item::RealTime));
        fix(Item::RealTime).unwrap();
    }
}
