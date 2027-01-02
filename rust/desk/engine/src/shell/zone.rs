//! The hour of other places. Windows keeps for each time zone how far it is from UTC and when its summer time begins and
//! ends (`TZI`); only the sum is done here, so that it can be tested with made-up zones.
use super::view::Time;
use std::sync::Mutex;
use winreg::RegKey;
use winreg::enums::HKEY_LOCAL_MACHINE;

/// When the clocks change, every year: the `week`th `day` of the week of `month` (5: the last one), at `minute` of the day.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Turn {
    month: u16,
    day: u16,
    week: u16,
    minute: i64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rules {
    /// Minutes that are added to the hour there to have UTC, out of summer time and in it.
    standard: i64,
    summer: i64,
    /// When summer time begins and ends. None: there is none.
    turns: Option<[Turn; 2]>,
}
const DAY: i64 = 24 * 60;
/// `TZI`: three numbers of minutes and two dates of Windows, 44 bytes.
fn parse(b: &[u8]) -> Option<Rules> {
    if b.len() != 44 {
        return None;
    }
    let long = |n: usize| i64::from(i32::from_le_bytes([b[n], b[n + 1], b[n + 2], b[n + 3]]));
    let word = |n: usize| u16::from_le_bytes([b[n], b[n + 1]]);
    // year, month, day of the week, day, hour, minute, second, milliseconds
    let turn = |n: usize| {
        let (year, month, day, week, hour, minute) = (word(n), word(n + 2), word(n + 4), word(n + 6), word(n + 8), word(n + 10));
        (year == 0 && (1..=12).contains(&month) && day < 7 && (1..=5).contains(&week) && hour < 24 && minute < 60).then(|| Turn { month, day, week, minute: i64::from(hour) * 60 + i64::from(minute) })
    };
    let bias = long(0);
    let (standard, summer) = (bias + long(4), bias + long(8));
    // no place is further than a day from UTC
    (standard.abs() <= DAY && summer.abs() <= DAY).then(|| Rules { standard, summer, turns: turn(28).zip(turn(12)).map(|(from, to)| [from, to]) })
}
/// Days since 1970-01-01, and back. The calendar of today for any year.
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let (era, yoe) = (y.div_euclid(400), y.rem_euclid(400));
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}
fn date(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}
/// 0 is Sunday.
fn weekday(days: i64) -> i64 {
    (days + 4).rem_euclid(7)
}
/// The minute of that change in `year`, as the clock there shows it just before.
fn turn(t: Turn, year: i64) -> i64 {
    let first = days(year, i64::from(t.month), 1);
    let end = if t.month == 12 { days(year + 1, 1, 1) } else { days(year, i64::from(t.month) + 1, 1) };
    let mut d = first + (i64::from(t.day) - weekday(first)).rem_euclid(7) + 7 * (i64::from(t.week) - 1);
    while d >= end {
        d -= 7;
    }
    d * DAY + t.minute
}
/// The hour there at `utc`, in minutes since 1970.
fn there_at(r: &Rules, utc: i64) -> Time {
    let summer = r.turns.is_some_and(|[from, to]| {
        let year = date((utc - r.standard).div_euclid(DAY)).0;
        let (from, to) = (turn(from, year) + r.standard, turn(to, year) + r.summer);
        // south of the equator summer goes over the new year
        if from <= to { utc >= from && utc < to } else { utc >= from || utc < to }
    });
    let local = utc - if summer { r.summer } else { r.standard };
    let (day, minute) = (local.div_euclid(DAY), local.rem_euclid(DAY));
    let (y, m, d) = date(day);
    Time { year: y.clamp(0, 9999) as u16, month: m as u16, week: weekday(day) as u16, day: d as u16, hour: (minute / 60) as u16, minute: (minute % 60) as u16 }
}
fn rules(zone: &str) -> Option<Rules> {
    // only the names that may be chosen: one written in the file by hand does not reach the registry
    let name = desk_model::options::ZONES.iter().map(|z| z.0).find(|z| !z.is_empty() && *z == zone)?;
    static KEPT: Mutex<Vec<(&str, Option<Rules>)>> = Mutex::new(vec![]);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(x) = kept.iter().find(|x| x.0 == name) {
        return x.1;
    }
    let key = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(format!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Time Zones\{name}"));
    let r = key.and_then(|k| k.get_raw_value("TZI")).ok().and_then(|v| parse(&v.bytes));
    kept.push((name, r));
    r
}
/// The hour of now in `zone`, one of `options::ZONES`. None: Windows does not say.
pub fn there(zone: &str) -> Option<Time> {
    rules(zone).map(|r| there_at(&r, super::feed::now().div_euclid(60_000)))
}

#[cfg(test)]
mod tests {
    use super::*;
    /// `from`, `to`: month, day of the week, week and hour of the beginning and of the end of summer time.
    fn tzi(bias: i32, from: [u16; 4], to: [u16; 4]) -> Vec<u8> {
        let date = |[month, day, week, hour]: [u16; 4]| [0, month, day, week, hour, 0, 0, 0].into_iter().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        [bias, 0, -60].into_iter().flat_map(i32::to_le_bytes).chain(date(to)).chain(date(from)).collect()
    }
    fn utc(y: i64, m: i64, d: i64, h: i64, min: i64) -> i64 {
        days(y, m, d) * DAY + h * 60 + min
    }
    fn said(r: &Rules, at: i64) -> (u16, u16, u16, u16) {
        let t = there_at(r, at);
        (t.month, t.day, t.hour, t.minute)
    }
    #[test]
    fn the_calendar_goes_and_comes_back() {
        for n in [-1, 0, 1, 58, 59, 60, 365, 11_016, 20_454, 47_540] {
            let (y, m, d) = date(n);
            assert_eq!(days(y, m, d), n);
        }
        assert_eq!((date(0), weekday(0), weekday(days(2026, 12, 29))), ((1970, 1, 1), 4, 2));
    }
    #[test]
    fn the_hour_of_a_place_follows_its_summer() {
        // north: from the second Sunday of March to the first of November
        let north = parse(&tzi(300, [3, 0, 2, 2], [11, 0, 1, 2])).unwrap();
        assert_eq!(said(&north, utc(2026, 3, 8, 6, 59)), (3, 8, 1, 59));
        assert_eq!(said(&north, utc(2026, 3, 8, 7, 0)), (3, 8, 3, 0));
        assert_eq!(said(&north, utc(2026, 11, 1, 5, 59)), (11, 1, 1, 59));
        assert_eq!(said(&north, utc(2026, 11, 1, 6, 0)), (11, 1, 1, 0));
        // south: summer goes over the new year, and the last week is the last one there is
        let south = parse(&tzi(-600, [10, 0, 1, 2], [4, 0, 5, 3])).unwrap();
        assert_eq!(said(&south, utc(2026, 1, 15, 0, 0)), (1, 15, 11, 0));
        assert_eq!(said(&south, utc(2026, 6, 15, 0, 0)), (6, 15, 10, 0));
        assert_eq!(said(&south, utc(2026, 12, 31, 20, 30)), (1, 1, 7, 30));
        assert_eq!(turn(south.turns.unwrap()[1], 2026), utc(2026, 4, 26, 3, 0));
        // no summer time
        let flat = parse(&tzi(180, [0; 4], [0; 4])).unwrap();
        assert_eq!((flat.turns, said(&flat, utc(2026, 1, 1, 2, 0))), (None, (12, 31, 23, 0)));
    }
    #[test]
    fn what_is_not_a_zone_is_not_one() {
        assert!(parse(&[0; 43]).is_none() && parse(&[]).is_none() && parse(&tzi(100_000, [0; 4], [0; 4])).is_none());
        assert!(parse(&tzi(0, [13, 9, 9, 99], [1, 0, 1, 0])).unwrap().turns.is_none());
        assert!(rules("").is_none() && rules(r"..\..\Run").is_none());
    }
}
