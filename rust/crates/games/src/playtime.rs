//! How long each game was open, day by day: the bars of the library and of the page of a game. The sessions are the ones
//! of `library::Library::sessions`, which DarkHub counts itself; what the stores say never comes in here.
use crate::game_page::{time, upper};
use crate::launch::Playing;
use crate::library::{Library, Session};
use crate::say::fill;
use crate::covers;
use chrono::{DateTime, Datelike, Days, Local, NaiveDate, NaiveTime, TimeDelta, TimeZone};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::{motion, ui};
use eframe::egui::{self, CornerRadius, FontId, Rect, Role, Sense, Stroke, Ui, UiBuilder, WidgetInfo, pos2, vec2};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Duration;

/// Days that are shown.
const DAYS: usize = 28;

// ------------------------------------------------------------------ counting
/// Since Windows started, without the time the PC slept: `Instant` counts that too.
pub fn awake() -> Duration {
    // straight from kernel32: the crate has it behind a feature that nothing else needs
    windows::core::link!("kernel32.dll" "system" fn QueryUnbiasedInterruptTime(t: *mut u64) -> windows::core::BOOL);
    let mut t = 0;
    let _ = unsafe { QueryUnbiasedInterruptTime(&mut t) };
    Duration::from_nanos(t.saturating_mul(100))
}

/// The time of the open game, in stretches: one that goes on after the PC slept is another one, on the day it happens.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Count {
    /// Start (milliseconds since 1970) and seconds of each stretch.
    pub parts: Vec<(i64, u64)>,
    began: Duration,
    /// How far the clock that counts sleep was ahead of the other at the last look.
    ahead: Duration,
}
/// A sleep shorter than this does not cut a stretch; it is not counted either.
const NAP: Duration = Duration::from_secs(60);
impl Count {
    /// The game is open now. `awake`: as above; `all`: the same with the time asleep; `now`: the clock on the wall.
    pub fn look(&mut self, awake: Duration, all: Duration, now: i64) {
        let ahead = all.saturating_sub(awake);
        if self.parts.is_empty() || ahead > self.ahead + NAP {
            self.parts.push((now, 0));
            (self.began, self.ahead) = (awake, ahead);
        } else if let Some(p) = self.parts.last_mut() {
            // counted, not subtracted from the clock on the wall: that one can be changed in the middle
            p.1 = p.1.max(awake.saturating_sub(self.began).as_secs());
        }
    }
    pub fn seconds(&self) -> u64 {
        self.parts.iter().map(|p| p.1).sum()
    }
}

/// Hours of play after which a pause is suggested; 0: never.
static REST: AtomicU32 = AtomicU32::new(0);
pub fn set_rest(hours: u32) {
    REST.store(hours, Relaxed);
}
/// How many pauses were due in a stretch of this length.
fn due(seconds: u64, hours: u32) -> u64 {
    if hours == 0 { 0 } else { seconds / (u64::from(hours) * 3600) }
}
/// Suggests a pause, once for each time it is due. `told`: how many were, in this stretch.
pub fn rest(name: &str, c: &Count, told: &mut u64) {
    let n = due(c.parts.last().map_or(0, |p| p.1), REST.load(Relaxed));
    if n > *told {
        let t = I18n::new(dh_core::settings::lang());
        let played = time(&t, c.parts.last().map_or(0, |p| p.1));
        dh_core::sys::notify(t.tx("Hora de uma pausa", "Time for a break"), &fill(t.tx("{h} seguidas de {n}. Levante um pouco e descanse os olhos.", "{h} of {n} in a row. Stand up for a bit and rest your eyes."), &[("h", &played), ("n", name)]), false);
    }
    *told = n; // less after a sleep: it starts again
}

// ---------------------------------------------------------------------- days
/// First moment of a day. Where the clock jumps over midnight the day starts at the first time there is.
fn start<Z: TimeZone>(z: &Z, d: NaiveDate) -> i64 {
    let at = d.and_time(NaiveTime::MIN);
    (0..=6).find_map(|n| z.from_local_datetime(&(at + TimeDelta::minutes(30 * n))).earliest()).map_or_else(|| at.and_utc().timestamp_millis(), |t: DateTime<Z>| t.timestamp_millis())
}

/// What was played on each of the last days.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Seen {
    /// Seconds of each day, oldest first; the last one is today.
    pub days: Vec<(NaiveDate, u64)>,
    /// Games of these days with their seconds, the longest first.
    pub top: Vec<(String, u64)>,
    /// Day of the first session there is, of these days or of before.
    pub first: Option<NaiveDate>,
}
impl Seen {
    pub fn all(&self) -> u64 {
        self.days.iter().map(|d| d.1).sum()
    }
    pub fn today(&self) -> u64 {
        self.days.last().map_or(0, |d| d.1)
    }
}
/// A session across midnight counts on both days. DarkHub follows one game at a time, so two sessions at the same hour only
/// come from a clock that was moved back: both were played, and both count. A day never has more than its own length.
fn seen<'a, Z: TimeZone>(z: &Z, today: NaiveDate, days: usize, sessions: impl Iterator<Item = (&'a str, i64, u64)>) -> Seen {
    let dates: Vec<NaiveDate> = (0..days as u64).rev().filter_map(|n| today.checked_sub_days(Days::new(n))).collect();
    // where each day starts, and where the last one ends
    let edges: Vec<i64> = dates.iter().copied().chain(today.succ_opt()).map(|d| start(z, d)).collect();
    let (mut sums, mut games, mut first) = (vec![0i64; dates.len()], HashMap::<&str, i64>::new(), None::<i64>);
    for (game, from, seconds) in sessions.filter(|s| s.2 > 0) {
        first = Some(first.map_or(from, |f| f.min(from)));
        let to = from.saturating_add(i64::try_from(seconds).unwrap_or(i64::MAX).saturating_mul(1000));
        for (sum, day) in sums.iter_mut().zip(edges.windows(2)) {
            let ms = to.min(day[1]).saturating_sub(from.max(day[0])).max(0);
            if ms > 0 {
                *sum += ms;
                *games.entry(game).or_default() += ms;
            }
        }
    }
    let days = dates.iter().zip(&sums).zip(edges.windows(2)).map(|((d, s), e)| (*d, ((*s).min(e[1] - e[0]) / 1000) as u64)).collect();
    let mut top: Vec<(String, u64)> = games.into_iter().map(|(g, ms)| (g.to_string(), (ms / 1000) as u64)).filter(|g| g.1 > 0).collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Seen { days, top, first: first.and_then(|ms| z.timestamp_millis_opt(ms).earliest()).map(|d| d.date_naive()) }
}

/// The days as they were last counted: again when a session came, when the open game went on, or on another day.
#[derive(Default)]
pub struct Kept {
    by: Option<(Arc<Library>, NaiveDate, u64)>,
    seen: Seen,
}
impl Kept {
    /// `only`: the id of one game. Without it, all the games that are not hidden.
    pub fn get(&mut self, l: &Arc<Library>, open: Option<&Playing>, only: Option<&str>) -> &Seen {
        let today = Local::now().date_naive();
        let live = open.map_or(0, |p| p.count.seconds() / 60);
        if !self.by.as_ref().is_some_and(|b| Arc::ptr_eq(&b.0, l) && (b.1, b.2) == (today, live)) {
            let shown = |g: &str| only.map_or_else(|| l.get(g).is_some_and(|g| !g.hidden), |o| o == g);
            let past = l.sessions.iter().map(|s| (s.game.as_str(), s.start, s.seconds));
            let now = open.into_iter().flat_map(|p| p.count.parts.iter().map(|c| (p.id.as_str(), c.0, c.1)));
            // one that just ended may still be here and already be there
            let now = now.filter(|n| !l.sessions.iter().rev().take(50).any(|s| s.start == n.1 && s.game == n.0));
            self.seen = seen(&Local, today, DAYS, past.chain(now).filter(|s| shown(s.0)));
            self.by = Some((l.clone(), today, live));
        }
        &self.seen
    }
}

/// The stretches of a session that ended, as they are kept.
pub fn stretches(s: &Session) -> Vec<Session> {
    let parts = if s.parts.is_empty() { vec![(s.start, s.seconds)] } else { s.parts.clone() };
    parts.into_iter().filter(|p| p.1 > 0).map(|(start, seconds)| Session { game: s.game.clone(), start, seconds, parts: vec![] }).collect()
}

// ------------------------------------------------------------------ painting
fn day(t: &I18n, d: NaiveDate) -> String {
    let week = [t.tx("seg", "Mon"), t.tx("ter", "Tue"), t.tx("qua", "Wed"), t.tx("qui", "Thu"), t.tx("sex", "Fri"), t.tx("sáb", "Sat"), t.tx("dom", "Sun")][d.weekday().num_days_from_monday() as usize];
    format!("{week}, {}", d.format(t.tx("%d/%m", "%m/%d")))
}
fn hours(t: &I18n, seconds: u64) -> String {
    if seconds == 0 { t.tx("nada", "nothing").into() } else { time(t, seconds) }
}
/// One bar for each day; the day under the mouse says its hours.
fn bars(ui: &Ui, r: Rect, t: &I18n, s: &Seen) {
    let resp = ui.interact(r, ui.scope_id().with("days"), Sense::hover());
    let said = format!("{}: {}. {}: {}", t.tx("Últimas 4 semanas", "Last 4 weeks"), hours(t, s.all()), t.tx("Hoje", "Today"), hours(t, s.today()));
    resp.widget_info(|| WidgetInfo::labeled(Role::Image, true, &said));
    let n = s.days.len();
    if n == 0 || !ui.is_rect_visible(r) {
        return;
    }
    let p = ui.painter();
    let words = |x: f32, a: egui::Align2, s: &str| _ = p.text(pos2(x, r.bottom()), a, s, theme::mono(10.0), P.muted);
    words(r.left(), egui::Align2::LEFT_BOTTOM, &s.days[0].0.format(t.tx("%d/%m", "%m/%d")).to_string());
    words(r.right(), egui::Align2::RIGHT_BOTTOM, t.tx("hoje", "today"));
    let area = r.with_max_y(r.bottom() - 16.0);
    let step = area.width() / n as f32;
    // a day of ten minutes is not as tall as the screen
    let top = s.days.iter().map(|d| d.1).max().unwrap_or(0).max(3600) as f32;
    let over = resp.hover_pos().map(|m| (((m.x - area.left()) / step).max(0.0) as usize).min(n - 1));
    let e = motion::enter(ui.ctx(), resp.id.with("grow"), motion::SLOW);
    for (i, (_, seconds)) in s.days.iter().enumerate() {
        let place = Rect::from_min_max(pos2(area.left() + step * i as f32, area.top()), pos2(area.left() + step * (i + 1) as f32, area.bottom()));
        let wide = (step * 0.62).clamp(2.0, 26.0);
        let tall = if *seconds == 0 { 2.0 } else { (area.height() * *seconds as f32 / top * e).max(4.0) };
        let bar = Rect::from_min_max(pos2(place.center().x - wide / 2.0, area.bottom() - tall), pos2(place.center().x + wide / 2.0, area.bottom()));
        let color = match () {
            () if *seconds == 0 => P.line_strong,
            () if over == Some(i) || i + 1 == n => P.violet,
            () => P.violet.gamma_multiply(0.55),
        };
        if over == Some(i) {
            p.rect_filled(place, 4.0, P.line.gamma_multiply(0.8));
        }
        let round = (wide / 3.0).min(4.0) as u8;
        p.rect_filled(bar, CornerRadius { nw: round, ne: round, sw: 0, se: 0 }, color);
    }
    p.hline(area.x_range(), area.bottom(), Stroke::new(1.0, P.line));
    if let Some((d, seconds)) = over.map(|i| s.days[i]) {
        resp.on_hover_text_at_pointer(format!("{}: {}", upper(&day(t, d)), hours(t, seconds)));
    }
}
/// A number with what it is over it, on the left of the bars. Gives the room that is left.
fn number(ui: &Ui, r: Rect, label: &str, value: &str) -> Rect {
    let a = ui::text_in(ui, label, FontId::proportional(12.0), P.muted, 170.0, 1);
    let b = ui::text_in(ui, value, theme::mono(17.0), P.strong, 170.0, 1);
    let wide = a.size().x.max(b.size().x).max(58.0);
    let y = r.center().y - (a.size().y + 3.0 + b.size().y) / 2.0;
    let under = y + a.size().y + 3.0;
    ui.painter().galley(pos2(r.left(), y), a, P.muted);
    ui.painter().galley(pos2(r.left(), under), b, P.strong);
    r.with_min_x(r.left() + wide + 22.0)
}
/// Before there is anything to show.
fn nothing(ui: &mut Ui, text: &str) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    ui.painter().add(ui::plate(r, P.card, P.line));
    ui::icon_at(ui, "Clock", pos2(r.left() + 24.0, r.center().y), 15.0, P.violet);
    let g = ui::text_in(ui, text, FontId::proportional(12.5), P.soft, r.width() - 60.0, 1);
    ui.painter().galley(pos2(r.left() + 42.0, r.center().y - g.size().y / 2.0), g, P.soft);
}
const TALL: f32 = 84.0;
/// The card of both pages: today, the four weeks and their bars. `more` gets what is left on the right, `need` wide.
fn card(ui: &mut Ui, t: &I18n, s: &Seen, need: f32, more: impl FnOnce(&mut Ui, Rect)) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), TALL), Sense::hover());
    ui.painter().add(ui::plate(r, P.card, P.line));
    let mut left = r.shrink2(vec2(16.0, 12.0));
    left = number(ui, left, t.tx("Hoje", "Today"), &if s.today() == 0 { "--".into() } else { time(t, s.today()) });
    // never taken for the total of a store; and before four weeks went by, it says since when it counts
    let whole = s.first.zip(s.days.first()).is_some_and(|(f, d)| f <= d.0);
    let label = match s.first {
        Some(f) if !whole => format!("{} {}", t.tx("Por aqui, desde", "From here, since"), f.format(t.tx("%d/%m", "%m/%d"))),
        _ => t.tx("Por aqui, 4 semanas", "From here, 4 weeks").into(),
    };
    left = number(ui, left, &label, &if s.all() == 0 { "--".into() } else { time(t, s.all()) });
    bars(ui, left.with_max_x(left.right() - need), t, s);
    more(ui, left.with_min_x(left.right() - need));
}

/// On the library. Some: the game that was clicked. `rest`: hours until a pause is suggested, which its button changes.
pub fn library(ui: &mut Ui, t: &I18n, l: &Library, s: &Seen, rest: &mut u32) -> Option<String> {
    if s.first.is_none() {
        nothing(ui, t.tx("Tempo de jogo por dia: começa a contar agora, nos jogos que você abrir por aqui.", "Playing time by day: it starts counting now, for the games you open from here."));
        return None;
    }
    let mut ask = None;
    const COVER: f32 = 40.0;
    const STEP: f32 = 104.0;
    let top: Vec<_> = s.top.iter().take(match ui.available_width() { 900.0.. => 3, 760.0.. => 2, _ => 0 }).filter_map(|(id, n)| Some((l.get(id)?, *n))).collect();
    card(ui, t, s, if top.is_empty() { 46.0 } else { 18.0 + STEP * top.len() as f32 + 36.0 }, |ui, r| {
        for (n, (g, seconds)) in top.iter().enumerate() {
            let place = Rect::from_min_size(pos2(r.left() + 18.0 + STEP * n as f32, r.top()), vec2(STEP - 8.0, r.height()));
            let resp = ui.interact(place, ui.scope_id().with(("playtime", &g.id)), Sense::click());
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{}: {}", g.name, time(t, *seconds))));
            let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::FAST);
            ui.painter().rect_filled(place.expand2(vec2(3.0, 5.0)), 8.0, P.raised.gamma_multiply(hot));
            covers::paint(ui, Rect::from_min_size(place.min, vec2(COVER, r.height())), g, 5.0);
            let text = if *seconds < 60 { "< 1 min".into() } else { time(t, *seconds) };
            let text = ui::text_in(ui, &text, theme::mono(11.5), P.soft.lerp_to_gamma(P.strong, hot), place.width() - COVER - 6.0, 2);
            ui.painter().galley(pos2(place.left() + COVER + 7.0, r.center().y - text.size().y / 2.0), text, P.soft);
            if resp.on_hover_text(format!("{}: {}", g.name, time(t, *seconds))).clicked() {
                ask = Some(g.id.clone());
            }
        }
        let mut c = ui.new_child(UiBuilder::new().max_rect(Rect::from_center_size(pos2(r.right() - 13.0, r.center().y), vec2(32.0, 32.0))));
        let name = t.tx("Lembrar de fazer uma pausa", "Remind me to take a break");
        let every = |n: u32| if n == 0 { t.tx("Nunca", "Never").to_string() } else { fill(t.tx("A cada {n} h de jogo", "Every {n} h of play"), &[("n", &n.to_string())]) };
        let b = ui::icon_button(&mut c, "Coffee", &format!("{name}: {}", every(*rest)));
        if *rest > 0 {
            ui.painter().circle_filled(b.rect.right_top() + vec2(-5.0, 5.0), 3.0, P.corona);
        }
        egui::Popup::menu(&b).show(|ui| {
            ui.label(egui::RichText::new(name).size(12.0).color(P.muted));
            for n in [0, 1, 2, 3, 4] {
                if ui::choice(ui, rest, n, every(n)).clicked() {
                    ui.close();
                }
            }
        });
    });
    ask
}
/// On the page of a game.
pub fn game(ui: &mut Ui, t: &I18n, s: &Seen) {
    match s.first {
        None => nothing(ui, t.tx("As horas de cada dia começam a contar na próxima vez que este jogo abrir por aqui.", "The hours of each day start counting the next time this game opens from here.")),
        Some(f) if s.all() == 0 => nothing(ui, &fill(t.tx("Não foi aberto por aqui nas últimas 4 semanas. O registro começa em {d}.", "Not opened from here in the last 4 weeks. The record starts on {d}."), &[("d", &f.format(t.tx("%d/%m/%Y", "%Y-%m-%d")).to_string())])),
        Some(_) => card(ui, t, s, 0.0, |_, _| {}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, Utc};
    const HOUR: i64 = 3_600_000;
    fn date(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }
    /// The hour of a day in December, in a place three hours behind.
    fn at(d: u32, h: u32, m: u32) -> i64 {
        here().from_local_datetime(&date(12, d).and_hms_opt(h, m, 0).unwrap()).unwrap().timestamp_millis()
    }
    fn here() -> FixedOffset {
        FixedOffset::west_opt(3 * 3600).unwrap()
    }
    fn days(s: &Seen) -> Vec<u64> {
        s.days.iter().map(|d| d.1).collect()
    }
    #[test]
    fn a_session_across_midnight_counts_on_both_days() {
        let s = seen(&here(), date(12, 26), 3, [("a", at(25, 23, 15), 2 * 3600)].into_iter());
        assert_eq!((days(&s), s.today(), s.all()), (vec![0, 45 * 60, 75 * 60], 75 * 60, 7200));
        assert_eq!((s.first, s.top), (Some(date(12, 25)), vec![("a".into(), 7200)]));
        // only its part inside the days that are shown
        let s = seen(&here(), date(12, 26), 1, [("a", at(25, 23, 15), 2 * 3600)].into_iter());
        assert_eq!((days(&s), s.top), (vec![75 * 60], vec![("a".into(), 75 * 60)]));
    }
    #[test]
    fn two_games_at_once_and_a_clock_moved_back() {
        // the clock went back an hour between the two: both were played
        let s = seen(&here(), date(12, 26), 2, [("a", at(26, 10, 0), 3600), ("b", at(26, 10, 30), 7200), ("a", at(26, 9, 30), 60)].into_iter());
        assert_eq!((s.today(), s.top), (3 * 3600 + 60, vec![("b".into(), 7200), ("a".into(), 3660)]));
        // a day has no more than its own hours, whatever the clock did
        let s = seen(&here(), date(12, 26), 1, [("a", at(26, 0, 0), 20 * 3600), ("b", at(26, 0, 0), 20 * 3600)].into_iter());
        assert_eq!(s.today(), 24 * 3600);
    }
    #[test]
    fn odd_sessions_break_nothing() {
        let odd = [("a", i64::MAX, 9), ("b", i64::MIN, u64::MAX), ("c", 0, u64::MAX), ("d", at(26, 1, 0), 0), ("e", at(28, 1, 0), 60)];
        let s = seen(&here(), date(12, 26), 28, odd.into_iter());
        assert_eq!((s.days.len(), s.today()), (28, 24 * 3600));
        assert!(!s.top.iter().any(|g| ["a", "d", "e"].contains(&g.0.as_str())));
        assert_eq!(seen(&Utc, date(12, 26), 28, [].into_iter()), Seen { days: (0..28).rev().map(|n| (date(12, 26) - Days::new(n), 0)).collect(), ..Default::default() });
    }
    #[test]
    fn a_sleep_opens_another_stretch_and_the_clock_changes_nothing() {
        let s = Duration::from_secs;
        let mut c = Count::default();
        c.look(s(100), s(500), 1000);
        c.look(s(160), s(560), -5 * HOUR); // the clock on the wall was changed
        assert_eq!((c.parts.clone(), c.seconds()), (vec![(1000, 60)], 60));
        // eight hours asleep, and it was still open in the morning
        c.look(s(163), s(563 + 8 * 3600), 9 * HOUR);
        c.look(s(263), s(663 + 8 * 3600), 10 * HOUR);
        assert_eq!((c.parts.clone(), c.seconds()), (vec![(1000, 60), (9 * HOUR, 100)], 160));
        // what was counted is never taken back
        c.look(s(0), s(0), 0);
        assert_eq!(c.seconds(), 160);
    }
    #[test]
    fn windows_tells_the_time_awake() {
        let (a, i) = (awake(), std::time::Instant::now());
        std::thread::sleep(Duration::from_millis(120));
        let (b, i) = (awake() - a, i.elapsed());
        assert!(!a.is_zero() && b.abs_diff(i) < Duration::from_millis(60), "{b:?} {i:?}");
    }
    #[test]
    fn a_pause_is_due_once_each_time() {
        assert_eq!([due(99 * 3600, 0), due(7199, 2), due(7200, 2), due(14_400, 2)], [0, 0, 1, 2]);
    }
    #[test]
    fn a_session_is_kept_by_stretches() {
        let s = |parts: Vec<(i64, u64)>| Session { game: "a".into(), start: 5, seconds: 60, parts };
        assert_eq!(stretches(&s(vec![])), [s(vec![])]);
        assert_eq!(stretches(&s(vec![(5, 40), (90, 0), (100, 20)])).iter().map(|s| (s.start, s.seconds)).collect::<Vec<_>>(), [(5, 40), (100, 20)]);
        assert!(stretches(&Session { seconds: 0, ..s(vec![]) }).is_empty());
    }
    /// The open game goes in, the hidden ones stay out, and one that has just been counted is not there twice.
    #[test]
    fn what_the_library_shows() {
        let game = |id: &str, hidden| crate::library::Game { id: id.into(), hidden, ..Default::default() };
        let now = Local::now().timestamp_millis();
        let one = |g: &str, start| Session { game: g.into(), start, seconds: 60, parts: vec![] };
        let l = Arc::new(Library { games: vec![game("a", false), game("b", true)], sessions: vec![one("a", now), one("b", now), one("gone", now)], ..Default::default() });
        let open = |start| Playing { id: "a".into(), name: "A".into(), dir: Default::default(), count: Count { parts: vec![(start, 120)], ..Default::default() }, waiting: false };
        // a minute from midnight a part of it is tomorrow's: the games are what is compared
        let ids = |s: &Seen| s.top.iter().map(|g| g.0.clone()).collect::<Vec<_>>();
        let mut k = Kept::default();
        assert_eq!(ids(k.get(&l, None, None)), ["a"]);
        let alone = k.get(&l, None, None).all();
        assert_eq!(k.get(&l, Some(&open(now)), None).all(), alone);
        assert_eq!(Kept::default().get(&l, Some(&open(now - 40 * 24 * HOUR)), None).first, Some((Local::now() - TimeDelta::days(40)).date_naive()));
        assert_eq!(ids(Kept::default().get(&l, None, Some("b"))), ["b"]);
    }
    /// Both cards, full and before there is anything, wide and narrow. A folder in `DH_RASTER` gets the pictures.
    #[test]
    fn the_cards_draw() {
        let today = date(12, 26);
        let game = |id: &str, name: &str| crate::library::Game { id: id.into(), name: name.into(), ..Default::default() };
        let l = Library { games: vec![game("a", "Half-Life 2"), game("b", "The Witcher 3: Wild Hunt"), game("c", "Celeste")], ..Default::default() };
        let of = |n: i64| [("a", 3, 5000u64), ("b", 2, 9000), ("c", 5, 1500), ("a", 4, 13_000)].into_iter().filter(move |g| n % g.1 == 0).map(move |g| (g.0, at(26, 20, 0) - n * 24 * HOUR, g.2 + n as u64 * 60));
        let full = seen(&here(), today, DAYS, (0..40).flat_map(of));
        let new = seen(&here(), today, DAYS, [("a", at(26, 19, 0), 40)].into_iter());
        let old = seen(&here(), today, DAYS, [("a", at(26, 19, 0) - 60 * 24 * HOUR, 4000)].into_iter());
        for (lang, wide) in [(dh_core::i18n::Lang::Pt, 1060), (dh_core::i18n::Lang::En, 660)] {
            let t = I18n::new(lang);
            let (size, mut rest) = ([wide, 560], 2);
            let px = crate::raster::shots::frame(size, 1.0, |ui| {
                ui.painter().rect_filled(ui.max_rect(), 0, P.panel);
                dh_core::ui::set_here(ui.ctx(), dh_core::ui::Here { id: "library", icon: "Gamepad2", tint: P.violet });
                ui.scope_builder(UiBuilder::new().max_rect(ui.max_rect().shrink(17.0)), |ui| {
                    for s in [&full, &new, &Seen::default()] {
                        assert!(ui.push_id(s.all(), |ui| library(ui, &t, &l, s, &mut rest)).inner.is_none());
                    }
                    for s in [&full, &old, &Seen::default()] {
                        ui.push_id(("game", s.all(), s.first), |ui| super::game(ui, &t, s));
                    }
                });
            });
            assert_eq!(rest, 2);
            crate::raster::shots::save(&format!("playtime-{wide}"), size, &px);
        }
    }
}
