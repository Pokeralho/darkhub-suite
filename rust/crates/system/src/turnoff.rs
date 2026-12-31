//! The PC turns off, restarts or sleeps by itself, once: after some minutes or at a time of the day. Windows itself keeps the
//! count to turn off or restart, so it also happens with DarkHub closed; only the sleep needs DarkHub open.
use chrono::{Local, NaiveTime, TimeZone, Timelike};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::{activity, settings, sys, ui};
use dh_optimizer::win;
use eframe::egui::{self, Color32, RichText, Ui, vec2};
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

const MIN: i64 = 60_000;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
pub enum What {
    #[default]
    Off,
    Restart,
    Sleep,
}
impl What {
    fn icon(self) -> &'static str {
        match self {
            Self::Off => "Power",
            Self::Restart => "RotateCcw",
            Self::Sleep => "Moon",
        }
    }
    fn name(self, t: &I18n) -> &'static str {
        match self {
            Self::Off => t.tx("Desligar", "Turn off"),
            Self::Restart => t.tx("Reiniciar", "Restart"),
            Self::Sleep => t.tx("Suspender", "Sleep"),
        }
    }
    fn will(self, t: &I18n) -> &'static str {
        match self {
            Self::Off => t.tx("O PC desliga", "The PC turns off"),
            Self::Restart => t.tx("O PC reinicia", "The PC restarts"),
            Self::Sleep => t.tx("O PC suspende", "The PC sleeps"),
        }
    }
}

/// What was asked, and when it was asked.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct Set {
    what: What,
    at: i64,
    made: i64,
}
const FILE: &str = "turnoff";
static SET: Mutex<Option<Set>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<Set>> {
    SET.lock().unwrap_or_else(|p| p.into_inner())
}
/// What is counting now. A minute after its time it did not happen, and there is nothing to count.
pub fn waiting() -> Option<Set> {
    lock().filter(|s| crate::now() < s.at + MIN)
}
fn hold(s: Option<Set>) {
    *lock() = s;
    settings::save_later(FILE, &s);
}

/// When Windows was last turned off, also with Fast Startup, which does not begin its clock again. 0: it does not say.
fn turned_off() -> i64 {
    let k = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"SYSTEM\CurrentControlSet\Control\Windows");
    let b = k.and_then(|k| k.get_raw_value("ShutdownTime")).ok().and_then(|v| <[u8; 8]>::try_from(&v.bytes[..]).ok());
    b.map_or(0, |b| i64::from_le_bytes(b) / 10_000 - 11_644_473_600_000)
}
/// Of an earlier DarkHub: Windows forgets the count when it starts, and nobody counted for a sleep.
fn still(s: Set, now: i64, boot: i64) -> bool {
    s.what != What::Sleep && s.at > now && s.made > boot
}
pub fn read() {
    let boot = crate::now() - unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } as i64;
    if let Some(s) = settings::load::<Option<Set>>(FILE).filter(|s| still(*s, crate::now(), boot.max(turned_off()))) {
        lock().get_or_insert(s);
    }
}

/// Numbers of Windows, which its text ends with in every language.
const ALREADY: &str = "1190";
const NOTHING: &str = "1116";

fn shutdown(args: &[&str]) -> Result<(), String> {
    win::tool("shutdown.exe", args).map(drop)
}
fn arguments(what: What, seconds: i64) -> [String; 3] {
    [if what == What::Restart { "/r" } else { "/s" }.into(), "/t".into(), seconds.clamp(1, 315_360_000).to_string()]
}

fn set(what: What, at: i64) -> Result<(), String> {
    cancel()?;
    let s = Set { what, at, made: crate::now() };
    if what == What::Sleep {
        hold(Some(s));
        std::thread::spawn(move || sleep_at(s));
        return Ok(());
    }
    let a = arguments(what, (at - crate::now()) / 1000);
    shutdown(&[&a[0], &a[1], &a[2]]).map_err(|e| if e.contains(ALREADY) { "other".into() } else { e })?;
    hold(Some(s));
    Ok(())
}
/// Only what was set here: the count of another program is not ours to stop.
fn cancel() -> Result<(), String> {
    match waiting() {
        Some(s) if s.what != What::Sleep => shutdown(&["/a"]).or_else(|e| if e.contains(NOTHING) { Ok(()) } else { Err(e) })?,
        _ => {}
    }
    hold(None);
    Ok(())
}

fn sleep_at(s: Set) {
    let mut told = false;
    loop {
        let left = s.at - crate::now();
        if *lock() != Some(s) {
            return; // cancelled, or another one was set
        }
        if left <= 0 {
            hold(None);
            // the PC slept over its time by itself: not again right after the person woke it
            if left > -MIN {
                // SAFETY: only asks Windows, which saves nothing of ours
                if !unsafe { windows::Win32::System::Power::SetSuspendState(false, false, false) } {
                    let t = I18n::new(settings::lang());
                    sys::notify("DarkHub", t.tx("O Windows não deixou o PC suspender.", "Windows did not let the PC sleep."), true);
                }
            }
            return;
        }
        if left <= MIN && !std::mem::replace(&mut told, true) {
            let t = I18n::new(settings::lang());
            sys::notify(t.tx("O PC vai suspender em 1 minuto", "The PC sleeps in 1 minute"), t.tx("Para cancelar, abra Manutenção no DarkHub.", "To cancel, open Maintenance in DarkHub."), true);
        }
        std::thread::sleep(Duration::from_millis(left.clamp(50, 1000) as u64));
    }
}

/// "2 h 05 min", "4:09" in the last ten minutes.
fn left(ms: i64) -> String {
    let s = (ms.max(0) + 999) / 1000;
    match s / 60 {
        0..10 => format!("{}:{:02}", s / 60, s % 60),
        m @ 10..60 => format!("{m} min"),
        m => format!("{} h {:02} min", m / 60, m % 60),
    }
}

/// For the tile of the page and the home page.
pub fn badge(t: &I18n) -> Option<(String, Color32)> {
    let s = waiting()?;
    Some((format!("{} {} {}", s.what.will(t), t.tx("em", "in"), left(s.at - crate::now())), P.warn))
}

#[derive(Clone, Copy, PartialEq)]
enum When {
    In(u32),
    /// Its own number of minutes, in the field.
    Own,
    At,
}
pub struct Card {
    what: What,
    when: When,
    own: u32,
    time: (u32, u32),
    can_sleep: Option<bool>,
    job: ui::Job<Result<(), String>>,
    error: Option<String>,
}
impl Default for Card {
    fn default() -> Self {
        Self { what: What::Off, when: When::In(60), own: 90, time: (23, 30), can_sleep: None, job: ui::Job::default(), error: None }
    }
}

/// The next time that the clock of the PC says so.
fn next(time: (u32, u32), now: i64) -> i64 {
    let (Some(n), Some(at)) = (Local.timestamp_millis_opt(now).single(), NaiveTime::from_hms_opt(time.0, time.1, 0)) else { return now + 60 * MIN };
    let of = |d: chrono::NaiveDate| Local.from_local_datetime(&d.and_time(at)).earliest().map(|d| d.timestamp_millis());
    let today = n.date_naive();
    // under half a minute away is tomorrow: nobody means "now" with it
    of(today).filter(|a| *a > now + MIN / 2).or_else(|| of(today + chrono::Days::new(1))).unwrap_or(now + 24 * 60 * MIN)
}

impl Card {
    fn at(&self, now: i64) -> i64 {
        match self.when {
            When::In(m) => now + i64::from(m) * MIN,
            When::Own => now + i64::from(self.own) * MIN,
            When::At => next(self.time, now),
        }
    }

    pub fn show(&mut self, ui: &mut Ui, t: &I18n) {
        if let Some(r) = self.job.poll() {
            self.error = r.unwrap_or_else(|()| Err(String::new())).err().map(|e| match &*e {
                "other" => t.tx("Outro programa já marcou um desligamento. Ele precisa acontecer ou ser cancelado antes.", "Another program already scheduled a shutdown. It has to happen or be cancelled first.").into(),
                e => crate::explain(t, e),
            });
        }
        let busy = self.job.running();
        ui::card(ui, |ui| {
            if let Some(s) = waiting() {
                let now = crate::now();
                self.counting(ui, t, s, now, busy);
                // the seconds only show in the last ten minutes
                ui.ctx().request_repaint_after(Duration::from_millis(if s.at - now < 10 * MIN { 250 } else { 5000 }));
            } else {
                self.choosing(ui, t, busy);
            }
            if let Some(e) = &self.error {
                ui.add_space(4.0);
                ui::notice(ui, P.bad, e);
            }
        });
    }

    fn counting(&mut self, ui: &mut Ui, t: &I18n, s: Set, now: i64, busy: bool) {
        ui.horizontal(|ui| {
            ui.set_min_height(44.0);
            ui::at_right(ui, |ui| {
                if busy {
                    ui::spinner(ui);
                } else if ui::go(ui, "X", t.tx("Cancelar", "Cancel"), true).clicked() {
                    self.job.start(ui.ctx(), cancel);
                }
            });
            ui::glyph(ui, s.what.icon(), P.warn, 40.0);
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(RichText::new(format!("{} {} {}", s.what.will(t), t.tx("em", "in"), left(s.at - now))).font(theme::display(17.0)).color(P.strong));
                let clock = Local.timestamp_millis_opt(s.at).single().map_or(String::new(), |d| d.format("%H:%M").to_string());
                let note = if s.what == What::Sleep { t.tx("Deixe o DarkHub aberto, mesmo minimizado.", "Leave DarkHub open, even minimized.") } else { t.tx("Vale mesmo com o DarkHub fechado. Salve tudo antes: os programas fecham sem perguntar.", "It happens even with DarkHub closed. Save everything first: programs close without asking.") };
                ui.add(egui::Label::new(RichText::new(format!("{} {clock}. {note}", t.tx("Às", "At"))).size(12.0).color(P.muted)).wrap());
            });
        });
    }

    fn choosing(&mut self, ui: &mut Ui, t: &I18n, busy: bool) {
        // a PC that cannot sleep is not offered it
        let sleeps = *self.can_sleep.get_or_insert_with(|| unsafe { windows::Win32::System::Power::IsPwrSuspendAllowed() });
        let now = crate::now();
        let at = self.at(now);
        let clock = Local.timestamp_millis_opt(at).single();
        let tomorrow = clock.zip(Local.timestamp_millis_opt(now).single()).is_some_and(|(a, n)| a.date_naive() != n.date_naive());
        // nothing is set yet
        let will = match self.what {
            What::Off => t.tx("Se marcar, o PC desliga", "If you set it, the PC turns off"),
            What::Restart => t.tx("Se marcar, o PC reinicia", "If you set it, the PC restarts"),
            What::Sleep => t.tx("Se marcar, o PC suspende", "If you set it, the PC sleeps"),
        };
        let when = format!("{}{}", if tomorrow { t.tx("amanhã às ", "tomorrow at ") } else { t.tx("hoje às ", "today at ") }, clock.map_or(String::new(), |d| format!("{:02}:{:02}", d.hour(), d.minute())));
        let said = format!("{will} {when}");
        let title = t.tx("Desligar o PC na hora marcada", "Turn the PC off at a set time");
        let mut go = false;
        ui::setting(ui, "Timer", title, &said, |ui| {
            if busy {
                ui::spinner(ui);
            } else {
                go = ui::act(ui, "Timer", t.tx("Marcar", "Schedule"), true).clicked();
            }
        });
        let named = |r: egui::Response, name: &str| r.ctx.accesskit_node_builder(r.id, |n| n.set_label(name));
        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(5.0, 6.0);
            ui.add_space(42.0);
            for w in [What::Off, What::Restart, What::Sleep] {
                if w != What::Sleep || sleeps {
                    ui::choice(ui, &mut self.what, w, w.name(t));
                }
            }
            ui.add_space(12.0);
            for (m, name) in [(15, "15 min"), (30, "30 min"), (60, "1 h"), (120, "2 h")] {
                ui::choice(ui, &mut self.when, When::In(m), name);
            }
            ui::choice(ui, &mut self.when, When::Own, t.tx("Outro tempo", "Other time"));
            if self.when == When::Own {
                named(ui.add(egui::DragValue::new(&mut self.own).range(1..=1440).suffix(" min")), t.tx("Minutos", "Minutes"));
            }
            ui::choice(ui, &mut self.when, When::At, t.tx("Em uma hora certa", "At a time of day"));
            if self.when == When::At {
                named(ui.add(egui::DragValue::new(&mut self.time.0).range(0..=23).custom_formatter(|v, _| format!("{v:02}"))), t.tx("Hora", "Hour"));
                ui.label(":");
                named(ui.add(egui::DragValue::new(&mut self.time.1).range(0..=59).custom_formatter(|v, _| format!("{v:02}"))), t.tx("Minuto", "Minute"));
            }
        });
        if go {
            self.error = None;
            let (what, name) = (self.what, format!("{} {when}", self.what.will(t)));
            self.job.start(ui.ctx(), move || set(what, at).inspect(|()| activity::add("maintenance", &name, "")));
        }
        ui.ctx().request_repaint_after(Duration::from_secs(20)); // the hour that it says goes on
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;

    fn at(d: u32, h: u32, m: u32, s: u32) -> i64 {
        Local.with_ymd_and_hms(2026, 6, d, h, m, s).unwrap().timestamp_millis()
    }
    #[test]
    fn a_time_of_the_day_is_today_or_tomorrow() {
        assert_eq!(next((23, 30), at(10, 22, 0, 0)), at(10, 23, 30, 0));
        assert_eq!(next((0, 15), at(10, 22, 0, 0)), at(11, 0, 15, 0));
        assert_eq!(next((22, 0), at(10, 22, 0, 0)), at(11, 22, 0, 0));
        assert_eq!(next((22, 0), at(10, 21, 59, 50)), at(11, 22, 0, 0), "ten seconds away nobody means now");
    }
    #[test]
    fn what_windows_is_asked() {
        assert_eq!(arguments(What::Off, 900), ["/s", "/t", "900"]);
        assert_eq!(arguments(What::Restart, -5), ["/r", "/t", "1"]);
    }
    #[test]
    fn the_time_that_is_left() {
        assert_eq!([3_600_000 * 2 + 5 * MIN, 59 * MIN, 10 * MIN, 249_000, 1, -5].map(left), ["2 h 05 min", "59 min", "10 min", "4:09", "0:01", "0:00"]);
    }
    #[test]
    fn a_count_of_before_the_start_of_windows_is_gone() {
        let s = |what, at| Set { what, at, made: 50 };
        assert!(still(s(What::Off, 200), 100, 10));
        assert!(!still(s(What::Off, 200), 100, 60), "Windows started after it");
        assert!(turned_off() < crate::now(), "a time that already was, or 0");
        assert!(!still(s(What::Off, 90), 100, 10) && !still(s(What::Sleep, 200), 100, 10));
    }
    /// Draws both faces; nothing is clicked, and nothing is asked of Windows.
    #[test]
    fn the_card_has_names_and_says_when() {
        use egui_kittest::{Harness, kittest::Queryable};
        for l in [Lang::Pt, Lang::En] {
            let t = I18n::new(l);
            let mut c = Card { when: When::At, ..Default::default() };
            let ready = |ui: &mut Ui| {
                egui_extras::install_image_loaders(ui.ctx());
                dh_core::theme::install(ui.ctx());
            };
            let h = Harness::new_ui(|ui| {
                ready(ui);
                c.choosing(ui, &t, false);
            });
            assert!(h.query_by_label(t.tx("Marcar", "Schedule")).is_some() && h.query_by_label(t.tx("Hora", "Hour")).is_some());
            drop(h);
            let h = Harness::new_ui(|ui| {
                ready(ui);
                c.counting(ui, &t, Set { what: What::Off, at: 30 * MIN, made: 0 }, 0, false);
            });
            assert!(h.query_by_label(t.tx("O PC desliga em 30 min", "The PC turns off in 30 min")).is_some() && h.query_by_label(t.tx("Cancelar", "Cancel")).is_some());
        }
    }

    /// Windows counts, says so, and forgets it on cancel. An hour away, so that a failure here turns nothing off soon.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_a_shutdown_is_scheduled_and_cancelled() {
        sys::only_in_vm();
        for what in [What::Off, What::Restart] {
            set(what, crate::now() + 60 * MIN).unwrap();
            assert_eq!(waiting().map(|s| s.what), Some(what));
            assert!(shutdown(&["/s", "/t", "7200"]).unwrap_err().contains(ALREADY), "Windows has one already");
            set(what, crate::now() + 90 * MIN).unwrap(); // another time takes the place of the first
            cancel().unwrap();
            assert!(waiting().is_none());
            assert!(shutdown(&["/a"]).unwrap_err().contains(NOTHING), "nothing is left counting");
        }
        // one of another program stays
        shutdown(&["/s", "/t", "7200"]).unwrap();
        assert_eq!(set(What::Off, crate::now() + 60 * MIN), Err("other".into()));
        shutdown(&["/a"]).unwrap();
        // cancelled outside: cancelling here is no error
        set(What::Off, crate::now() + 60 * MIN).unwrap();
        shutdown(&["/a"]).unwrap();
        cancel().unwrap();
    }
}
