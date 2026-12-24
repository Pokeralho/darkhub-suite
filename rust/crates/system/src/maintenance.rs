//! Scheduled maintenance: tasks that run by themselves while DarkHub is open.
use crate::{activity, clam, feeds, temp, winget};
use chrono::{Datelike, Duration as Days, Local, NaiveTime, TimeZone, Timelike};
use dh_core::i18n::I18n;
use dh_core::theme::P;
use dh_core::{Cx, settings, ui};
use eframe::egui::{self, RichText, Ui};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::atomic::AtomicBool;
use std::sync::{LazyLock, Mutex, MutexGuard};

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

/// How the PC is being used.
#[derive(Clone, Copy, Debug)]
struct Use {
    full_screen: bool,
    battery: bool,
    /// Without keyboard or mouse (ms).
    idle: i64,
}

fn in_use() -> Use {
    use windows::Win32::System::{Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS}, SystemInformation::GetTickCount};
    use windows::Win32::UI::{Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO}, Shell::{QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState}};
    unsafe {
        let mut p = SYSTEM_POWER_STATUS::default();
        let mut l = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        Use {
            full_screen: SHQueryUserNotificationState().is_ok_and(|s| [QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, QUNS_PRESENTATION_MODE].contains(&s)),
            battery: GetSystemPowerStatus(&mut p).is_ok() && p.ACLineStatus == 0,
            idle: if GetLastInputInfo(&mut l).as_bool() { i64::from(GetTickCount().wrapping_sub(l.dwTime)) } else { 0 },
        }
    }
}

/// May a due task start? On time, only a full-screen app holds it. Late, it waits for the PC to be free, but not forever:
/// 4 hours with DarkHub open, or 30 minutes once it is 3 days late (a PC that is only on while in use).
fn may_start(u: Use, late: i64, waited: i64) -> bool {
    let free = !u.full_screen && (late < 5 * MIN || !u.battery && u.idle >= 5 * MIN);
    free || waited >= 4 * 60 * MIN || late >= 3 * 24 * 60 * MIN && waited >= 30 * MIN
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
    tasks: std::collections::BTreeMap<String, Plan>,
    history: Vec<Entry>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(load()));
static RUNNING: Mutex<Option<&'static str>> = Mutex::new(None);

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|p| p.into_inner())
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
    State { tasks: IDS.iter().filter_map(|id| Some((id.to_string(), serde_json::from_value(v["tasks"][*id].clone()).ok()?))).collect(), history: vec![] }
}

pub fn work(id: &str, p: &Plan) -> Result<([u64; 2], String), String> {
    match id {
        "cleanTemp" => {
            let f = temp::clean();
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
            clam::update(&AtomicBool::new(false), |_| {}).map(|()| ([1, 0], String::new()))
        }
        _ if p.options.install => winget::update_all(&AtomicBool::new(false), &mut |_| {}).and_then(|(ok, left)| if ok == 0 && left > 0 { Err(format!("none-updated:{left}")) } else { Ok(([(ok + left) as u64, ok as u64], "installed".into())) }),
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
    }
    let plan = state().tasks.get(id).cloned().unwrap_or_default();
    let at = crate::now();
    let r = std::panic::catch_unwind(|| work(id, &plan)).unwrap_or_else(|_| Err("panic".into()));
    let mut s = state();
    if let Some(p) = s.tasks.get_mut(id) {
        p.last_attempt_at = Some(at);
        if r.is_ok() {
            // only a success moves the plan forward
            (p.last_run_at, p.failures) = (Some(at), 0);
        } else {
            p.failures += 1;
        }
    }
    let (ok, error) = (r.is_ok(), r.as_ref().err().cloned().unwrap_or_default());
    let (n, note) = r.unwrap_or_default();
    s.history.insert(0, Entry { id: id.into(), at, ok, manual, error, n, note });
    s.history.truncate(200);
    let _ = settings::save("maintenance", &*s); // tried again with the next run
    drop(s);
    *RUNNING.lock().unwrap_or_else(|p| p.into_inner()) = None;
    ok
}

fn name(t: &I18n, id: &str) -> String {
    t.t(&format!("maint.task.{}", if id == "wingetUpdates" { "winget" } else { id })).into()
}

fn summary(t: &I18n, e: &Entry) -> String {
    if !e.ok {
        if let Some(n) = e.error.strip_prefix("none-updated:") {
            return t.tx("Nenhuma das {n} atualizações foi instalada. Em PowerShell e ferramentas, atualize uma por vez para ver o motivo.", "None of the {n} updates was installed. In PowerShell and tools, update one at a time to see why.").replace("{n}", n);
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

#[derive(Default)]
pub struct Page {
    /// Asking before installing updates by itself.
    ask: bool,
    /// A plan still being dragged or typed: saved when the user lets go.
    edit: Option<(&'static str, Plan)>,
}

fn change(id: &str, f: impl FnOnce(&mut Plan)) {
    let mut s = state();
    if let Some(p) = s.tasks.get_mut(id) {
        let mut n = p.clone();
        f(&mut n);
        p.choose(&n.clean(id), crate::now());
    }
    let _ = settings::save("maintenance", &*s);
}

fn week(t: &I18n) -> [&str; 7] {
    [t.tx("domingo", "Sunday"), t.tx("segunda", "Monday"), t.tx("terça", "Tuesday"), t.tx("quarta", "Wednesday"), t.tx("quinta", "Thursday"), t.tx("sexta", "Friday"), t.tx("sábado", "Saturday")]
}

impl dh_core::Page for Page {
    fn start(&mut self, ctx: &egui::Context) {
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(120));
            // since when each due task is waiting for the PC to be free
            let mut waiting = std::collections::HashMap::new();
            loop {
                for id in IDS {
                    let now = crate::now();
                    let due = {
                        let mut s = state();
                        if s.tasks.get_mut(id).is_some_and(|p| p.mend(now)) {
                            let _ = settings::save("maintenance", &*s); // mended again at the next start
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
                        ctx.request_repaint();
                    }
                }
                std::thread::sleep(std::time::Duration::from_secs(60));
            }
        });
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        ui::title(ui, t.t("nav.maintenance"), t.t("maint.subtitle"));
        let (plans, history) = {
            let s = state();
            (s.tasks.clone(), s.history.iter().take(20).cloned().collect::<Vec<_>>())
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
        for id in IDS {
            let p = &plans[id];
            let mut n = self.edit.take_if(|e| e.0 == id).map_or_else(|| p.clone(), |e| e.1);
            ui::card(ui, |ui| {
                let last = p.last_run_at.map_or(t.t("maint.never").into(), |d| t.t("maint.last").replace("{d}", &crate::when(d)));
                let next = p.due(crate::now()).map(|d| if d > crate::now() { t.t("maint.next").replace("{d}", &crate::when(d)) } else { t.tx("Atrasada: roda quando o PC estiver livre", "Late: runs when the PC is free").into() }).unwrap_or_default();
                let sub = [last, next].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
                crate::row(ui, &name(t, id), &sub, |ui| {
                    dh_core::ui::check(ui, &mut n.enabled, if p.enabled { t.tx("Ligada", "On") } else { t.tx("Desligada", "Off") });
                    if running == Some(id) {
                        dh_core::ui::spinner(ui);
                    } else if ui::button(ui, t.t("maint.runNow"), running.is_none()).clicked() {
                        let ctx = ui.ctx().clone();
                        let done = name(t, id);
                        std::thread::spawn(move || {
                            if run(id, true) {
                                activity::add(&done, "");
                            }
                            ctx.request_repaint();
                        });
                    }
                });
                ui::help(ui, t.t(&format!("maint.desc.{}", if id == "wingetUpdates" { "winget" } else { id })));
                if p.enabled {
                    ui.horizontal(|ui| {
                        let label = |f: &str| t.t(match f { "daily" => "maint.daily", "monthly" => "maint.monthly", _ => "maint.weekly" }).to_string();
                        let combo = dh_core::ui::combo((id, "f")).selected_text(label(&n.freq)).show_ui(ui, |ui| {
                            for f in ["daily", "weekly", "monthly"] {
                                dh_core::ui::choice(ui, &mut n.freq, f.to_string(), label(f));
                            }
                        });
crate::named(&combo.response, t.tx("Frequência", "Frequency"));
                        if n.freq == "weekly" {
                            let combo = dh_core::ui::combo((id, "w")).selected_text(week(t)[n.weekday as usize]).show_ui(ui, |ui| {
                                for (i, d) in week(t).iter().enumerate() {
                                    dh_core::ui::choice(ui, &mut n.weekday, i as u32, *d);
                                }
                            });
crate::named(&combo.response, t.tx("Dia da semana", "Day of the week"));
                        } else if n.freq == "monthly" {
                            ui.label(t.t("maint.day"));
                            ui.add(egui::DragValue::new(&mut n.day).range(1..=28));
                        }
                        ui.label(t.t("maint.at"));
                        let time = clock(&n.time).unwrap_or(NaiveTime::MIN);
                        let (mut h, mut m) = (time.hour(), time.minute());
                        ui.add(egui::DragValue::new(&mut h).range(0..=23).custom_formatter(|v, _| format!("{v:02}")));
                        ui.label(":");
                        ui.add(egui::DragValue::new(&mut m).range(0..=59).custom_formatter(|v, _| format!("{v:02}")));
                        n.time = format!("{h:02}:{m:02}");
                    });
                }
                if id == "wingetUpdates" {
                    let mut on = n.options.install;
                    if dh_core::ui::check(ui, &mut on, t.t("maint.install")).on_hover_text(t.t("maint.installHelp")).changed() {
                        if on { self.ask = true } else { n.options.install = false }
                    }
                }
            });
            if n != *p {
                if ui.input(|i| i.pointer.any_down()) || ui.ctx().egui_wants_keyboard_input() {
                    self.edit = Some((id, n));
                } else {
                    change(id, |p| *p = n);
                }
            }
        }
        ui::card(ui, |ui| {
            crate::row(ui, t.t("maint.task.saves"), t.tx("Os backups dos seus jogos são configurados na tela de saves.", "Backups of your games are set up on the saves screen."), |ui| {
                if ui::button(ui, t.tx("Abrir", "Open"), true).clicked() {
                    *cx.go = Some("savebackup");
                }
            });
        });
        ui::help(ui, t.t("maint.tray"));
        ui.add_space(10.0);
        ui::section(ui, t.t("maint.history"));
        if history.is_empty() {
            ui::help(ui, t.tx("Nenhuma tarefa rodou ainda.", "No task has run yet."));
        }
        for e in history {
            ui.horizontal(|ui| {
                ui::icon(ui, if e.ok { "CheckCircle2" } else { "XCircle" }, 14.0, if e.ok { P.ok } else { P.bad });
                crate::row(ui, &name(t, &e.id), &summary(t, &e), |ui| {
                    let m = if e.manual { format!(" · {}", t.t("maint.manual")) } else { String::new() };
                    ui.label(RichText::new(format!("{}{m}", crate::when(e.at))).size(12.0).color(P.muted));
                });
            });
        }
        if running.is_some() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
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
        for busy in [u(true, false, 60), u(false, true, 60), u(false, false, 1)] {
            assert!(!may_start(busy, 60 * MIN, 60 * MIN) && may_start(busy, 60 * MIN, 240 * MIN) && may_start(busy, 4320 * MIN, 30 * MIN));
        }
        println!("{:?}", in_use());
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
