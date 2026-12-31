//! Scheduled maintenance: tasks that run by themselves while DarkHub is open.
use crate::security::look::{self, Known};
use crate::{clam, feeds, temp, turnoff, winget};
use chrono::{Datelike, Duration as Days, Local, NaiveTime, TimeZone, Timelike};
use dh_core::i18n::I18n;
use dh_core::sys::{Use, in_use};
use dh_core::theme::{self, P};
use dh_core::{Background, Cx, activity, nav, settings, sys, ui};
use eframe::egui::{self, FontId, RichText, Sense, Ui, pos2, vec2};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock};

const IDS: [&str; 4] = ["cleanTemp", "securityLists", "clamav", "wingetUpdates"];

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Options {
    pub install: bool,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct Plan {
    enabled: bool,
    enabled_at: Option<i64>,
    freq: String,
    time: String,
    /// 0 = Sunday
    weekday: u32,
    day: u32,
    pub options: Options,
    last_run_at: Option<i64>,
    last_attempt_at: Option<i64>,
    failures: u32,
}
impl Default for Plan {
    fn default() -> Self {
        Self { enabled: false, enabled_at: None, freq: "weekly".into(), time: "03:00".into(), weekday: 0, day: 1, options: Options::default(), last_run_at: None, last_attempt_at: None, failures: 0 }
    }
}

fn standard(id: &str) -> Plan {
    let p = |freq: &str, time: &str, weekday| Plan { freq: freq.into(), time: time.into(), weekday, ..Default::default() };
    match id {
        "securityLists" => p("daily", "04:00", 0),
        "clamav" => p("daily", "04:30", 0),
        "wingetUpdates" => p("weekly", "12:00", 6),
        _ => p("weekly", "03:00", 0),
    }
}

fn clock(s: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(s, "%H:%M").ok()
}

impl Plan {
    fn clean(mut self, id: &str) -> Self {
        let d = standard(id);
        if !["daily", "weekly", "monthly"].contains(&self.freq.as_str()) {
            self.freq = d.freq;
        }
        self.time = clock(&self.time).map_or(d.time, |t| t.format("%H:%M").to_string());
        self.weekday = if self.weekday > 6 { d.weekday } else { self.weekday };
        self.day = self.day.clamp(1, 28);
        self
    }

    /// The first planned moment strictly after `from`, on this PC's clock.
    fn next(&self, from: i64) -> i64 {
        let Some(f) = Local.timestamp_millis_opt(from).single() else { return i64::MAX };
        let time = clock(&self.time).unwrap_or(NaiveTime::MIN);
        let mut d = f.date_naive();
        for _ in 0..400 {
            let right = match self.freq.as_str() {
                "weekly" => d.weekday().num_days_from_sunday() == self.weekday,
                "monthly" => d.day() == self.day,
                _ => true,
            };
            if right {
                // an hour skipped by daylight saving time runs one hour later
                let at = Local.from_local_datetime(&d.and_time(time)).earliest().or_else(|| Local.from_local_datetime(&(d.and_time(time) + Days::hours(1))).earliest());
                if let Some(a) = at.map(|a| a.timestamp_millis()).filter(|a| *a > from) {
                    return a;
                }
            }
            d += Days::days(1);
        }
        i64::MAX
    }

    /// Dates recorded with the clock ahead become now, so counting goes on from here. True when something changed.
    fn mend(&mut self, now: i64) -> bool {
        let mut fixed = false;
        for d in [&mut self.enabled_at, &mut self.last_run_at, &mut self.last_attempt_at] {
            if d.is_some_and(|x| x > now) {
                *d = Some(now);
                fixed = true;
            }
        }
        // turned on by an edition that did not write when
        if self.enabled && self.enabled_at.is_none() && self.last_run_at.is_none() {
            self.enabled_at = Some(now);
            fixed = true;
        }
        fixed
    }

    /// The user's choices. A new time counts from now: a moment already past in the new plan is not a missed one.
    fn choose(&mut self, n: &Self, now: i64) {
        let new = !self.enabled || (&self.freq, &self.time, self.weekday, self.day) != (&n.freq, &n.time, n.weekday, n.day);
        (self.enabled, self.freq, self.time, self.weekday, self.day, self.options) = (n.enabled, n.freq.clone(), n.time.clone(), n.weekday, n.day, n.options.clone());
        if self.enabled && new {
            (self.enabled_at, self.last_attempt_at, self.failures) = (Some(now), None, 0);
        }
    }

    /// When it should run. A moment missed with the PC off runs once at the next check; after a failure it tries
    /// again in 1, 2, 4... hours, never later than the next planned moment.
    fn due(&self, now: i64) -> Option<i64> {
        if !self.enabled {
            return None;
        }
        // `min`: a run recorded with the clock ahead must not hold the task until that date
        let anchor = self.last_run_at.unwrap_or(0).max(self.enabled_at.unwrap_or(0)).min(now);
        let slot = self.next(if anchor == 0 { now } else { anchor });
        let failed = self.last_attempt_at.filter(|a| *a > self.last_run_at.unwrap_or(0));
        Some(failed.map_or(slot, |f| slot.max((f + (3_600_000 << self.failures.saturating_sub(1).min(6))).min(self.next(f)))))
    }
}

const MIN: i64 = 60_000;

/// May a due task start? Never over a game or anything else in full screen: it starts when that ends. On time, nothing else holds
/// it. Late, it waits for the PC to be free, but not forever: 4 hours with DarkHub open, or 30 minutes once it is 3 days late (a PC
/// that is only on while in use).
fn may_start(u: Use, late: i64, waited: i64) -> bool {
    let free = late < 5 * MIN || !u.battery && u.idle >= 5 * MIN;
    !u.full_screen && (free || waited >= 4 * 60 * MIN || late >= 3 * 24 * 60 * MIN && waited >= 30 * MIN)
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
struct Entry {
    id: String,
    at: i64,
    ok: bool,
    manual: bool,
    error: String,
    /// What was done, by task: files and bytes; lists and failures; updates found and installed.
    n: [u64; 2],
    note: String,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
struct State {
    tasks: BTreeMap<String, Plan>,
    history: Vec<Entry>,
    /// What was on when all of it was switched off together.
    paused: Vec<String>,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static RUNNING: Mutex<Option<&'static str>> = Mutex::new(None);
/// The person does not want to wait for the one that is running.
static STOP: AtomicBool = AtomicBool::new(false);
/// The ones that stop when asked; the others take seconds.
fn stops(id: &str) -> bool {
    matches!(id, "clamav" | "wingetUpdates")
}

/// The first time it reads the disk: a page asks `ready`.
fn state() -> MutexGuard<'static, State> {
    STATE.get_or_init(|| Mutex::new(load())).lock().unwrap_or_else(|p| p.into_inner())
}
/// `None` until somebody read the disk.
fn ready() -> Option<MutexGuard<'static, State>> {
    STATE.get().map(|s| s.lock().unwrap_or_else(|p| p.into_inner()))
}
/// Behind the page, with the lock already free.
fn save(s: &State) {
    settings::save_later("maintenance", s);
}

fn load() -> State {
    let mut s = if settings::data_dir().join("maintenance.json").is_file() {
        settings::load::<State>("maintenance")
    } else {
        std::fs::read(settings::electron_dir().join("maintenance.json")).map(|b| import(&b)).unwrap_or_default()
    };
    for id in IDS {
        let p = s.tasks.remove(id).unwrap_or_else(|| standard(id)).clean(id);
        s.tasks.insert(id.into(), p);
    }
    s
}

/// The Electron edition's plans; its history has another format and stays there.
fn import(b: &[u8]) -> State {
    let v: Value = serde_json::from_slice(b).unwrap_or_default();
    State { tasks: IDS.iter().filter_map(|id| Some((id.to_string(), serde_json::from_value(v["tasks"][*id].clone()).ok()?))).collect(), ..Default::default() }
}

pub fn work(id: &str, p: &Plan) -> Result<([u64; 2], String), String> {
    match id {
        "cleanTemp" => {
            let f = temp::clean(temp::updates().is_some()).ok_or("busy")?;
            temp::count(2); // what is left, for the home page
            Ok(([f.files, f.bytes], String::new()))
        }
        "securityLists" => {
            let (ok, bad) = feeds::update_enabled(None);
            if ok == 0 && bad > 0 { Err(feeds::state().feeds.values().map(|f| f.error.clone()).find(|e| !e.is_empty()).unwrap_or_default()) } else { Ok(([ok as u64, bad as u64], if ok + bad == 0 { "none".into() } else { String::new() })) }
        }
        "clamav" => {
            if !clam::installed() {
                return Ok(([0, 0], "none".into()));
            }
            clam::update(&STOP, |_| {}).map(|()| ([1, 0], String::new()))
        }
        _ if p.options.install => winget::update_all(&STOP, &mut |_| {}).and_then(|(ok, left)| if ok == 0 && left > 0 { Err(format!("none-updated:{left}")) } else { Ok(([(ok + left) as u64, ok as u64], "installed".into())) }),
        _ => winget::updates().map(|l| ([l.len() as u64, 0], l.iter().take(20).map(|u| u.name.as_str()).collect::<Vec<_>>().join(", "))),
    }
}

/// True when it ran and worked.
fn run(id: &'static str, manual: bool) -> bool {
    {
        let mut r = RUNNING.lock().unwrap_or_else(|p| p.into_inner());
        if r.is_some() {
            return false;
        }
        *r = Some(id);
        STOP.store(false, Relaxed);
    }
    let plan = state().tasks.get(id).cloned().unwrap_or_default();
    let at = crate::now();
    let r = std::panic::catch_unwind(|| work(id, &plan)).unwrap_or_else(|_| Err("panic".into()));
    let mut s = state();
    if let Some(p) = s.tasks.get_mut(id) {
        p.last_attempt_at = Some(at);
        if r.is_ok() || r.as_ref().is_err_and(|e| e == "cancelled") {
            // a failure does not move the plan forward; what the person stopped does not come back in an hour
            (p.last_run_at, p.failures) = (Some(at), 0);
        } else {
            p.failures += 1;
        }
    }
    let (ok, error) = (r.is_ok(), r.as_ref().err().cloned().unwrap_or_default());
    let (n, note) = r.unwrap_or_default();
    s.history.insert(0, Entry { id: id.into(), at, ok, manual, error, n, note });
    s.history.truncate(200);
    save(&s);
    drop(s);
    *RUNNING.lock().unwrap_or_else(|p| p.into_inner()) = None;
    ok
}

fn name(t: &I18n, id: &str) -> String {
    t.t(&format!("maint.task.{}", if id == "wingetUpdates" { "winget" } else { id })).into()
}
fn icon(id: &str) -> &'static str {
    match id {
        "cleanTemp" => "Eraser",
        "securityLists" => "ShieldAlert",
        "clamav" => "ShieldCheck",
        _ => "Package",
    }
}

/// The next task of all, and when.
fn next(s: &State, now: i64) -> Option<(&'static str, i64)> {
    IDS.iter().filter_map(|id| Some((*id, s.tasks.get(*id)?.due(now)?))).min_by_key(|x| x.1)
}

/// "hoje às 03:00", "domingo às 03:00", "15/01 às 03:00".
fn day(t: &I18n, at: i64, now: i64) -> String {
    let [Some(a), Some(n)] = [at, now].map(|x| Local.timestamp_millis_opt(x).single()) else { return "--".into() };
    let d = match (a.date_naive() - n.date_naive()).num_days() {
        0 => t.tx("hoje", "today").into(),
        1 => t.tx("amanhã", "tomorrow").into(),
        2..7 => week(t)[a.weekday().num_days_from_sunday() as usize].to_string(),
        _ => a.format(t.tx("%d/%m", "%b %d")).to_string(),
    };
    format!("{d} {} {}", t.t("maint.at"), a.format("%H:%M"))
}

/// What comes next in a few words, for the home page. `None` in front: not read yet; inside: nothing is scheduled.
pub fn coming(t: &I18n) -> Option<Option<String>> {
    let (s, now) = (ready()?, crate::now());
    Some(next(&s, now).map(|(_, at)| if at > now { day(t, at, now) } else { t.tx("quando o PC estiver livre", "when the PC is free").into() }))
}

/// Reads the plans: not from `show`.
pub fn read() {
    drop(state());
}

/// What runs on each of the next seven days, by the hour.
fn ahead(tasks: &BTreeMap<String, Plan>, now: i64) -> [Vec<(i64, &'static str)>; 7] {
    let mut days: [Vec<(i64, &'static str)>; 7] = Default::default();
    let date = |at: i64| Local.timestamp_millis_opt(at).single().map(|d| d.date_naive());
    let Some(today) = date(now) else { return days };
    for id in IDS {
        let Some(p) = tasks.get(id) else { continue };
        let mut at = p.due(now).map(|d| d.max(now)); // late: as soon as the PC is free
        while let Some((n, d)) = at.and_then(|a| Some((a, usize::try_from((date(a)? - today).num_days()).ok().filter(|d| *d < 7)?))) {
            days[d].push((n, id));
            at = Some(p.next(n));
        }
    }
    days.iter_mut().for_each(|d| d.sort());
    days
}

fn summary(t: &I18n, e: &Entry) -> String {
    if !e.ok {
        if let Some(n) = e.error.strip_prefix("none-updated:") {
            return t.tx("Nenhuma das {n} atualizações foi instalada. Em PowerShell, atualize uma por vez para ver o motivo.", "None of the {n} updates was installed. In PowerShell, update one at a time to see why.").replace("{n}", n);
        }
        if e.error == "busy" {
            return t.tx("Outra limpeza estava rodando.", "Another cleaning was running.").into();
        }
        return crate::explain(t, &e.error);
    }
    let [a, b] = e.n;
    match e.id.as_str() {
        "cleanTemp" => t.t("maint.sum.clean").replace("{mb}", &t.bytes(b as f64)).replace("{n}", &a.to_string()),
        "securityLists" if e.note == "none" => t.t("maint.sum.noLists").into(),
        "securityLists" => {
            let mut s = t.t("maint.sum.lists").replace("{n}", &a.to_string());
            if b > 0 {
                s += ", ";
                s += &t.t("maint.sum.failed").replace("{f}", &b.to_string());
            }
            s
        }
        "clamav" => t.t(if e.note == "none" { "maint.sum.noClam" } else { "maint.sum.clam" }).into(),
        _ if e.note == "installed" => t.t("maint.sum.wingetInstalled").replace("{i}", &b.to_string()).replace("{n}", &a.to_string()),
        _ => format!("{}{}{}", t.t("maint.sum.winget").replace("{n}", &a.to_string()), if e.note.is_empty() { "" } else { ": " }, e.note),
    }
}

/// The mark of a run: only what did all of its work is green.
fn mark(e: &Entry) -> (&'static str, egui::Color32) {
    let part = match e.id.as_str() {
        "securityLists" => e.n[1] > 0,
        "wingetUpdates" => e.note == "installed" && e.n[1] < e.n[0],
        _ => false,
    };
    match (e.ok, part) {
        (false, _) => ("XCircle", P.bad),
        (_, true) => ("AlertTriangle", P.warn),
        _ => ("Check", P.ok),
    }
}

#[derive(Default)]
pub struct Page {
    /// Asking before installing updates by itself.
    ask: bool,
    /// A plan still being dragged or typed: saved when the user lets go.
    edit: Option<(&'static str, Plan)>,
    reading: bool,
    /// Does DarkHub start with Windows? `None` inside: could not be read.
    auto: Known<Option<bool>>,
    set_auto: ui::Job<Result<(), String>>,
    turnoff: turnoff::Card,
    /// The part that another page asked for: brought into sight once.
    want: Option<String>,
    msg: crate::Msg,
}

fn change(id: &str, f: impl FnOnce(&mut Plan)) {
    let mut s = state();
    if let Some(p) = s.tasks.get_mut(id) {
        let mut n = p.clone();
        f(&mut n);
        p.choose(&n.clean(id), crate::now());
    }
    save(&s);
}

/// All of it off, or on again as it was; without a "before", the cleaning.
fn switch_all(s: &mut State, on: bool, now: i64) {
    let ids: Vec<String> = if on {
        Some(std::mem::take(&mut s.paused)).filter(|l| !l.is_empty()).unwrap_or_else(|| vec![IDS[0].into()])
    } else {
        s.tasks.iter().filter(|x| x.1.enabled).map(|x| x.0.clone()).collect()
    };
    for id in &ids {
        if let Some(p) = s.tasks.get_mut(id) {
            let n = Plan { enabled: on, ..p.clone() };
            p.choose(&n, now);
        }
    }
    if !on {
        s.paused = ids;
    }
}

fn week(t: &I18n) -> [&str; 7] {
    [t.tx("domingo", "Sunday"), t.tx("segunda", "Monday"), t.tx("terça", "Tuesday"), t.tx("quarta", "Wednesday"), t.tx("quinta", "Thursday"), t.tx("sexta", "Friday"), t.tx("sábado", "Saturday")]
}
fn short(day: &str) -> String {
    day.chars().take(3).collect()
}

/// The next seven days as seven cards, with the mark of each task on its day.
fn calendar(ui: &mut Ui, t: &I18n, tasks: &BTreeMap<String, Plan>, now: i64) {
    let (days, tint) = (ahead(tasks, now), ui::here(ui.ctx()).tint);
    let today = Local.timestamp_millis_opt(now).single().unwrap_or_default().date_naive();
    ui::spans(ui, 104.0, 7, &[(1, 86.0); 7], |ui, n| {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 86.0), Sense::hover());
        let (date, l) = (today + Days::days(n as i64), &days[n]);
        let name = match n {
            0 => t.tx("hoje", "today").into(),
            1 => t.tx("amanhã", "tomorrow").into(),
            _ => format!("{} {}", short(week(t)[date.weekday().num_days_from_sunday() as usize]), date.day()),
        };
        let what: Vec<String> = l.iter().map(|(at, id)| format!("{} {}", Local.timestamp_millis_opt(*at).single().map_or(String::new(), |d| d.format("%H:%M").to_string()), self::name(t, id))).collect();
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{name}: {}", what.join(", "))));
        ui.painter().add(ui::plate(r, if l.is_empty() { P.card.gamma_multiply(0.5) } else { P.card }, if n == 0 { P.line_strong } else { P.line }));
        let day = ui::text_in(ui, &name, if n == 0 { theme::semibold(12.0) } else { FontId::proportional(12.0) }, if l.is_empty() { P.muted } else { P.strong }, r.width() - 24.0, 1);
        ui.painter().galley(r.min + vec2(12.0, 10.0), day, P.text);
        if n == 0 && days.iter().all(Vec::is_empty) {
            let none = ui::text_in(ui, t.tx("Nada marcado. Ligue uma tarefa abaixo", "Nothing planned. Switch a task on below"), FontId::proportional(11.5), P.muted, r.width() - 24.0, 3);
            ui.painter().galley(r.min + vec2(12.0, 30.0), none, P.muted);
        }
        let step = 38.0f32.min((r.width() - 20.0) / l.len().max(1) as f32);
        for (i, (at, id)) in l.iter().enumerate() {
            let c = pos2(r.left() + 25.0 + step * i as f32, r.top() + 45.0);
            ui::glyph_at(ui, icon(id), tint, egui::Rect::from_center_size(c, vec2(27.0, 27.0)), 0.0);
            if step > 30.0 && let Some(d) = Local.timestamp_millis_opt(*at).single() {
                ui.painter().text(pos2(c.x, r.bottom() - 15.0), egui::Align2::CENTER_CENTER, d.format("%H:%M"), theme::mono(10.0), P.muted);
            }
        }
        if !what.is_empty() {
            resp.on_hover_text(what.join("\n"));
        }
    });
}

impl Page {
    /// When it runs: how often, on which day, at what time.
    fn schedule(ui: &mut Ui, t: &I18n, n: &mut Plan) {
        let named = |r: egui::Response, name: &str| r.ctx.accesskit_node_builder(r.id, |n| n.set_label(name));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(5.0, 6.0);
            ui.add_space(42.0);
            for (f, k) in [("daily", "maint.daily"), ("weekly", "maint.weekly"), ("monthly", "maint.monthly")] {
                ui::choice(ui, &mut n.freq, f.to_string(), t.t(k));
            }
            ui.add_space(8.0);
            if n.freq == "weekly" {
                for (i, d) in week(t).iter().enumerate() {
                    let r = ui::choice(ui, &mut n.weekday, i as u32, short(d));
                    named(r, d);
                }
                ui.add_space(8.0);
            } else if n.freq == "monthly" {
                ui.label(RichText::new(t.t("maint.day")).color(P.muted));
                named(ui.add(egui::DragValue::new(&mut n.day).range(1..=28)), t.t("maint.day"));
                ui.add_space(8.0);
            }
            if ui.available_size_before_wrap().x < 112.0 {
                // the hour and the minutes stay together
                ui.end_row();
                ui.set_row_height(26.0);
                ui.add_space(42.0);
            }
            ui.label(RichText::new(t.t("maint.at")).color(P.muted));
            let time = clock(&n.time).unwrap_or(NaiveTime::MIN);
            let (mut h, mut m) = (time.hour(), time.minute());
            named(ui.add(egui::DragValue::new(&mut h).range(0..=23).custom_formatter(|v, _| format!("{v:02}"))), t.tx("Hora", "Hour"));
            ui.label(":");
            named(ui.add(egui::DragValue::new(&mut m).range(0..=59).custom_formatter(|v, _| format!("{v:02}"))), t.tx("Minuto", "Minute"));
            n.time = format!("{h:02}:{m:02}");
        });
    }

    fn task(&mut self, ui: &mut Ui, t: &I18n, id: &'static str, p: &Plan, running: Option<&'static str>, last: Option<&Entry>) {
        let now = crate::now();
        let mut n = self.edit.take_if(|e| e.0 == id).map_or_else(|| p.clone(), |e| e.1);
        let line = match (running == Some(id), p.due(now)) {
            (true, _) => match temp::now().run.filter(|r| id == "cleanTemp" && r.cleaning) {
                Some(r) => format!("{} {}", t.bytes(r.sum().bytes as f64), t.tx("liberados até agora", "freed so far")),
                None => t.tx("Rodando agora", "Running now").into(),
            },
            (_, Some(d)) if d > now => t.t("maint.next").replace("{d}", &day(t, d, now)),
            (_, Some(_)) => t.tx("Atrasada: roda quando o PC estiver livre", "Late: runs when the PC is free").into(),
            _ if last.is_none() && p.last_run_at.is_none() => format!("{}. {}", t.tx("Desligada", "Off"), t.t("maint.never")),
            _ => t.tx("Desligada", "Off").into(),
        };
        ui.push_id(id, |ui| ui::card(ui, |ui| {
            let name = name(t, id);
            let about = format!("maint.desc.{}", if id == "wingetUpdates" { "winget" } else { id });
            ui::setting(ui, icon(id), &name, &line, |ui| {
                ui::switch(ui, &mut n.enabled, &name);
                ui.add_space(6.0);
                if running == Some(id) {
                    if stops(id) && ui::act(ui, "StopFill", t.tx("Parar", "Stop"), !STOP.load(Relaxed)).clicked() {
                        STOP.store(true, Relaxed);
                    }
                    ui::spinner(ui);
                } else {
                    let r = ui::act(ui, "Play", t.t("maint.runNow"), running.is_none()).on_disabled_hover_text(t.tx("Espere: outra tarefa está rodando", "Wait: another task is running"));
                    r.ctx.accesskit_node_builder(r.id, |n| n.set_label(format!("{}: {name}", t.t("maint.runNow"))));
                    if r.clicked() {
                        let (ctx, done) = (ui.ctx().clone(), name.clone());
                        std::thread::spawn(move || {
                            if run(id, true) {
                                activity::add("maintenance", &done, "");
                            }
                            ctx.request_repaint_of(egui::ViewportId::ROOT);
                        });
                    }
                }
                ui::tip(ui, t.t(&about));
            });
            let done = match (last, p.last_run_at) {
                (Some(e), _) if e.ok || e.error == "cancelled" => Some((mark(e).0, mark(e).1, format!("{}: {}", look::ago(t, e.at), summary(t, e)))),
                (Some(e), _) => Some((mark(e).0, mark(e).1, format!("{} {}: {}", t.tx("Falhou", "Failed"), look::ago(t, e.at), summary(t, e)))),
                (None, Some(d)) => Some(("Check", P.ok, look::ago(t, d))),
                _ => None,
            };
            if let Some((sign, color, said)) = done {
                ui.horizontal(|ui| {
                    ui.add_space(42.0);
                    ui::icon(ui, sign, 13.0, color);
                    ui.add(egui::Label::new(RichText::new(&said).size(12.0).color(P.soft)).truncate());
                });
            }
            if p.enabled {
                ui.add_space(2.0);
                Self::schedule(ui, t, &mut n);
                if id == "wingetUpdates" {
                    ui.horizontal(|ui| {
                        ui.add_space(42.0);
                        let mut on = n.options.install;
                        if ui::check(ui, &mut on, t.t("maint.install")).on_hover_text(t.t("maint.installHelp")).changed() {
                            if on { self.ask = true } else { n.options.install = false }
                        }
                    });
                }
            }
        }));
        if n != *p {
            if ui.input(|i| i.pointer.any_down()) || ui.ctx().egui_wants_keyboard_input() {
                self.edit = Some((id, n));
            } else {
                change(id, |p| *p = n);
            }
        }
    }

    fn past(ui: &mut Ui, t: &I18n, history: &[Entry]) {
        look::timeline(ui, t, history, |e| e.at, |e| (if e.ok { icon(&e.id) } else { "XCircle" }, mark(e).1, name(t, &e.id), summary(t, e)), |ui, e| {
            if e.manual {
                ui::badge(ui, t.t("maint.manual"), P.muted);
            }
        });
    }

    /// Nothing runs with DarkHub closed: it says so, with the way out.
    fn awake(&mut self, ui: &mut Ui, t: &I18n) {
        self.auto.keep(ui.ctx(), |out| {
            out.send(sys::AUTOSTART.get().and_then(|a| a.0()));
        });
        if let Some(r) = self.set_auto.poll() {
            self.auto.again();
            if let Err(e) = r.unwrap_or_else(|()| Err(String::new())) {
                self.msg = Some((false, format!("{} {}", t.tx("O DarkHub não foi posto para abrir com o Windows.", "DarkHub was not set to start with Windows."), crate::explain(t, &e))));
            }
        }
        if self.auto.get() != Some(&Some(false)) {
            let more = if self.auto.get() == Some(&Some(true)) { t.tx(" Ele já abre com o Windows.", " It already starts with Windows.") } else { "" };
            ui::help(ui, &format!("{}{more}", t.tx("As tarefas rodam com o DarkHub aberto, inclusive minimizado perto do relógio.", "Tasks run while DarkHub is open, including minimized near the clock.")));
            return;
        }
        let busy = self.set_auto.running();
        look::group(ui, |ui| look::line(ui, "Power", P.warn, t.tx("As tarefas só rodam com o DarkHub aberto", "Tasks only run while DarkHub is open"), t.tx("Ele não abre com o Windows: uma tarefa perdida espera até você abrir", "It does not start with Windows: a missed task waits until you open it"), |ui| {
            if busy {
                ui::spinner(ui);
                return;
            }
            let mut on = false;
            if ui::switch(ui, &mut on, t.tx("Iniciar com o Windows", "Start with Windows")).changed() {
                self.set_auto.start(ui.ctx(), || sys::AUTOSTART.get().map_or(Ok(()), |a| a.1(true)));
            }
            ui.label(RichText::new(t.tx("Iniciar com o Windows", "Start with Windows")).size(12.5).color(P.soft));
        }));
    }
}

impl dh_core::Page for Page {
    fn start(&mut self, ctx: &egui::Context) {
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            read();
            turnoff::read();
            std::thread::sleep(std::time::Duration::from_secs(120));
            // since when each due task is waiting for the PC to be free
            let mut waiting = std::collections::HashMap::new();
            loop {
                for id in IDS {
                    let now = crate::now();
                    let due = {
                        let mut s = state();
                        if s.tasks.get_mut(id).is_some_and(|p| p.mend(now)) {
                            save(&s);
                        }
                        s.tasks.get(id).and_then(|p| p.due(now)).filter(|d| *d <= now)
                    };
                    let Some(due) = due else {
                        waiting.remove(id);
                        continue;
                    };
                    let since = *waiting.entry(id).or_insert_with(std::time::Instant::now);
                    if may_start(in_use(), now - due, since.elapsed().as_millis() as i64) {
                        waiting.remove(id);
                        run(id, false);
                        ctx.request_repaint_of(egui::ViewportId::ROOT);
                    }
                }
                std::thread::sleep(std::time::Duration::from_secs(60));
            }
        });
    }

    fn background(&self, t: &I18n) -> Option<Background> {
        let (s, now) = (ready()?, crate::now());
        let line = match next(&s, now) {
            Some((id, at)) if at > now => format!("{}, {}", name(t, id), day(t, at, now)),
            Some((id, _)) => format!("{}, {}", name(t, id), t.tx("quando o PC estiver livre", "when the PC is free")),
            None => t.tx("Limpeza, listas de segurança e programas em dia, na hora que você escolher", "Cleaning, security lists and programs up to date, at the time you choose").into(),
        };
        Some(Background { on: s.tasks.values().any(|p| p.enabled), line })
    }

    fn set_background(&mut self, on: bool, _: &egui::Context) {
        let mut s = state();
        switch_all(&mut s, on, crate::now());
        save(&s);
    }

    /// "turnoff", "history" or a task of `IDS`.
    fn open_tab(&mut self, tab: &str) {
        self.want = (!tab.is_empty()).then(|| tab.into());
    }

    fn badge(&self, t: &I18n) -> Option<(String, egui::Color32)> {
        if let Some(b) = turnoff::badge(t) {
            return Some(b);
        }
        if RUNNING.lock().unwrap_or_else(|p| p.into_inner()).is_some() {
            return Some((t.tx("Rodando agora", "Running now").into(), P.ok));
        }
        Some((coming(t)??, P.muted))
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        ui::head(ui, t, |_| {});
        look::said(ui, t, &mut self.msg);
        let Some((tasks, history, last)) = ready().map(|s| (s.tasks.clone(), s.history.iter().take(20).cloned().collect::<Vec<_>>(), IDS.map(|id| s.history.iter().find(|e| e.id == id).cloned()))) else {
            if !std::mem::replace(&mut self.reading, true) {
                let ctx = ui.ctx().clone();
                std::thread::spawn(move || {
                    read();
                    turnoff::read();
                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                });
            }
            ui::waiting(ui, t, None, 5, 74.0);
            return;
        };
        let running = *RUNNING.lock().unwrap_or_else(|p| p.into_inner());
        if self.ask {
            let text = t.tx("O winget vai instalar todas as atualizações em silêncio, aceitando os termos de cada programa. Um programa aberto pode ser fechado durante a atualização.", "winget will install every update silently, accepting each program's terms. An open program may be closed during its update.");
            if let Some(yes) = ui::confirm(ui.ctx(), t, "maint-install", t.t("maint.install"), text, t.tx("Ligar", "Turn on")) {
                self.ask = false;
                if yes {
                    change("wingetUpdates", |p| p.options.install = true);
                }
            }
        }
        calendar(ui, t, &tasks, crate::now());
        ui.add_space(4.0);
        self.awake(ui, t);
        ui.add_space(4.0);
        let want = self.want.take();
        let part = |ui: &mut Ui, id: &str, add: &mut dyn FnMut(&mut Ui)| {
            let r = ui.scope(add).response.rect;
            if want.as_deref() == Some(id) {
                ui.scroll_to_rect(r, Some(egui::Align::Center));
            }
        };
        for (id, last) in IDS.into_iter().zip(&last) {
            part(ui, id, &mut |ui| self.task(ui, t, id, &tasks[id], running, last.as_ref()));
        }
        ui::card(ui, |ui| {
            ui::setting(ui, "Archive", t.t("maint.task.saves"), t.tx("Fica na página dos saves, jogo por jogo", "It is on the page of the saves, game by game"), |ui| {
                if ui::more(ui, t.tx("Abrir", "Open")).clicked() {
                    nav::go_to(cx, "savebackup", "");
                }
            });
        });
        part(ui, "turnoff", &mut |ui| self.turnoff.show(ui, t));
        ui.add_space(10.0);
        if !history.is_empty() {
            part(ui, "history", &mut |ui| Self::past(ui, t, &history));
        }
        if running.is_some() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> i64 {
        Local.with_ymd_and_hms(y, m, d, h, min, 0).earliest().unwrap().timestamp_millis()
    }
    fn plan(freq: &str, time: &str) -> Plan {
        Plan { enabled: true, freq: freq.into(), time: time.into(), weekday: 0, day: 15, ..Default::default() }
    }
    /// The harness refuses controls that a screen reader could not name; a plan that is off shows none of these.
    #[test]
    fn the_schedule_has_names() {
        use egui_kittest::{Harness, kittest::Queryable};
        for (freq, name) in [("daily", "Hora"), ("weekly", "terça"), ("monthly", "dia")] {
            let h = Harness::new_ui_state(|ui, n: &mut Plan| Page::schedule(ui, &I18n::new(dh_core::i18n::Lang::Pt), n), plan(freq, "03:00"));
            assert!(h.query_all_by_label(name).count() > 0 && h.query_all_by_label("Minuto").count() == 1 && h.state().time == "03:00", "{freq}");
        }
    }
    #[test]
    fn next_moment() {
        assert_eq!(plan("daily", "03:00").next(at(2026, 6, 10, 3, 0)), at(2026, 6, 11, 3, 0));
        assert_eq!(plan("daily", "03:00").next(at(2026, 6, 10, 2, 59)), at(2026, 6, 10, 3, 0));
        // 14 June 2026 is a Sunday
        assert_eq!(plan("weekly", "03:00").next(at(2026, 6, 10, 12, 0)), at(2026, 6, 14, 3, 0));
        assert_eq!(plan("weekly", "03:00").next(at(2026, 6, 14, 3, 0)), at(2026, 6, 21, 3, 0));
        assert_eq!(plan("monthly", "03:00").next(at(2026, 12, 15, 4, 0)), at(2027, 1, 15, 3, 0));
    }
    #[test]
    fn missed_runs_once_and_failures_wait() {
        let mut p = plan("daily", "03:00");
        p.enabled_at = Some(at(2026, 6, 10, 12, 0));
        assert_eq!(p.due(at(2026, 6, 10, 12, 1)), Some(at(2026, 6, 11, 3, 0)));
        // off for days: due since the first missed moment, and after running only tomorrow
        assert!(p.due(at(2026, 6, 20, 9, 0)).unwrap() <= at(2026, 6, 20, 9, 0));
        p.last_run_at = Some(at(2026, 6, 20, 9, 0));
        assert_eq!(p.due(at(2026, 6, 20, 9, 1)), Some(at(2026, 6, 21, 3, 0)));
        p.last_attempt_at = Some(at(2026, 6, 21, 3, 0));
        p.failures = 2;
        assert_eq!(p.due(at(2026, 6, 21, 3, 1)), Some(at(2026, 6, 21, 5, 0)));
        p.failures = 9;
        assert_eq!(p.due(at(2026, 6, 21, 3, 1)), Some(at(2026, 6, 22, 3, 0)));
        p.enabled = false;
        assert_eq!(p.due(0), None);
    }
    #[test]
    fn changing_the_plan_or_the_clock_does_not_run_or_block() {
        let now = at(2026, 6, 10, 12, 0);
        let mut p = plan("weekly", "03:00");
        (p.enabled_at, p.last_attempt_at, p.failures) = (Some(at(2026, 5, 1, 0, 0)), Some(at(2026, 6, 10, 11, 0)), 3);
        let mut n = p.clone();
        (n.freq, n.time) = ("daily".into(), "11:00".into());
        p.choose(&n, now);
        assert_eq!((p.due(now), p.failures), (Some(at(2026, 6, 11, 11, 0)), 0), "11:00 today is past, not missed");
        n.options.install = true;
        p.choose(&n, now + 1);
        assert_eq!(p.enabled_at, Some(now), "an option does not restart the count");
        // ran with the clock two years ahead
        p.last_run_at = Some(at(2028, 1, 1, 0, 0));
        assert!(p.mend(now) && !p.mend(now));
        assert_eq!(p.due(at(2026, 6, 12, 0, 0)), Some(at(2026, 6, 11, 11, 0)));
        // on since an edition that did not write when
        let mut p = plan("daily", "03:00");
        assert!(p.mend(now) && p.due(at(2026, 6, 12, 0, 0)) == Some(at(2026, 6, 11, 3, 0)));
    }
    #[test]
    fn late_tasks_wait_but_not_forever() {
        let u = |full_screen, battery, idle| Use { full_screen, battery, idle: idle * MIN };
        assert!(may_start(u(false, true, 0), 0, 0) && !may_start(u(true, false, 60), 0, 0), "on time");
        assert!(may_start(u(false, false, 5), 60 * MIN, 0));
        assert!(!may_start(u(true, false, 60), 60 * MIN, 240 * MIN) && !may_start(u(true, false, 60), 4320 * MIN, 600 * MIN), "never in the middle of a game");
        for busy in [u(false, true, 60), u(false, false, 1)] {
            assert!(!may_start(busy, 60 * MIN, 60 * MIN) && may_start(busy, 60 * MIN, 240 * MIN) && may_start(busy, 4320 * MIN, 30 * MIN));
        }
        println!("{:?}", in_use());
    }
    #[test]
    fn the_next_days_and_what_comes_first() {
        // a Wednesday
        let now = at(2026, 6, 10, 12, 0);
        let on = |p: Plan| Plan { enabled_at: Some(now), ..p };
        let s = State { tasks: [("cleanTemp".into(), on(plan("weekly", "03:00"))), ("clamav".into(), on(plan("daily", "04:30"))), ("wingetUpdates".into(), Plan::default())].into(), ..Default::default() };
        let l = ahead(&s.tasks, now);
        assert_eq!(l.iter().map(Vec::len).collect::<Vec<_>>(), [0, 1, 1, 1, 2, 1, 1]);
        assert_eq!(l[4], [(at(2026, 6, 14, 3, 0), "cleanTemp"), (at(2026, 6, 14, 4, 30), "clamav")]);
        assert_eq!(next(&s, now), Some(("clamav", at(2026, 6, 11, 4, 30))));
        // missed while the PC was off: today, and only once
        let late = ahead(&s.tasks, at(2026, 6, 16, 9, 0));
        assert_eq!((late[0].len(), late[1].len()), (2, 1));
        let t = I18n::new(dh_core::i18n::Lang::Pt);
        assert_eq!([0, 1, 4, 9].map(|d| day(&t, at(2026, 6, 10 + d, 3, 0), now)), ["hoje às 03:00", "amanhã às 03:00", "domingo às 03:00", "19/06 às 03:00"]);
        assert_eq!(day(&I18n::new(dh_core::i18n::Lang::En), at(2026, 6, 19, 3, 0), now), "Jun 19 at 03:00");
    }
    #[test]
    fn one_switch_for_all_brings_back_what_was_on() {
        let on = |s: &State| s.tasks.iter().filter(|x| x.1.enabled).map(|x| x.0.clone()).collect::<Vec<_>>();
        let mut s = State { tasks: IDS.map(|id| (id.to_string(), standard(id))).into(), ..Default::default() };
        switch_all(&mut s, true, 5);
        assert_eq!(on(&s), ["cleanTemp"], "nothing was on before: the cleaning");
        s.tasks.get_mut("clamav").unwrap().enabled = true;
        switch_all(&mut s, false, 6);
        assert!(on(&s).is_empty() && next(&s, 6).is_none());
        switch_all(&mut s, true, 7);
        assert_eq!(on(&s), ["clamav", "cleanTemp"]);
        assert_eq!(s.tasks["clamav"].enabled_at, Some(7), "counts from now: nothing runs at once");
    }
    #[test]
    fn electron_plans_come_in_clean() {
        let s = import(br#"{"tasks":{"cleanTemp":{"enabled":true,"freq":"hourly","time":"9:5","weekday":9,"day":40,"options":{},"lastRunAt":null},"saveBackups":{"enabled":true}},"history":[{"x":1}]}"#);
        assert_eq!(s.tasks.len(), 1);
        let p = s.tasks["cleanTemp"].clone().clean("cleanTemp");
        assert_eq!((p.enabled, p.freq.as_str(), p.time.as_str(), p.weekday, p.day), (true, "weekly", "09:05", 0, 28));
        assert!(import(b"junk").tasks.is_empty());
    }
}
