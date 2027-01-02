//! Which chip is on a memory module: overclocking memory is a matter of the chip, and the brand does not say it. Three
//! places tell: the module itself (its SPD, read through the driver of the sensors), the part number, for the makers that
//! put the chip in it, and the label on the module, that the person can copy.
use dh_core::i18n::I18n;
use dh_core::{proc, sensors::lhm, sys};
use regex::Regex;
use std::sync::LazyLock;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sure {
    /// The module said it.
    Read,
    /// The part number or the label has it.
    Code,
    /// Only the speed the kit was sold for points to it.
    Likely,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Die {
    pub maker: String,
    /// Gigabits of each chip.
    pub gb: Option<f32>,
    /// "B-die", "CJR", "Rev. E"; empty: only the maker is known.
    pub rev: String,
    pub sure: Sure,
}
impl Die {
    fn new(maker: &str, gb: impl Into<Option<f32>>, rev: impl Into<String>, sure: Sure) -> Self {
        Self { maker: maker.into(), gb: gb.into(), rev: rev.into(), sure }
    }
    pub fn name(&self, t: &I18n) -> String {
        let gb = self.gb.map(|g| format!(", {} Gb", t.num(f64::from(g), 0))).unwrap_or_default();
        if self.rev.is_empty() { format!("{}{gb}", self.maker) } else { format!("{} {}{gb}", self.maker, self.rev) }
    }
}
/// What `DarkHub.HwSensors.exe --memory` read from one module.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spd {
    part: String,
    maker: String,
    gb: Option<f32>,
    stepping: u8,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// PawnIO is not installed.
    Driver,
    /// It is, and something does not let it open; with the code of Windows.
    Blocked(Option<u32>),
    /// This PC cannot use it.
    Unsupported,
    Admin,
    /// The controller of this board did not answer.
    Silent,
}

/// Asks the modules. It takes a few seconds: never call it from the screen.
pub fn read() -> Result<Vec<Spd>, Why> {
    if !sys::elevated() {
        return Err(Why::Admin);
    }
    let mut c = proc::hidden(lhm::checked_exe().map_err(|_| Why::Silent)?);
    c.arg("--memory");
    parse(&proc::output(c, Duration::from_secs(30)).map_err(|_| Why::Silent)?)
}
fn parse(text: &str) -> Result<Vec<Spd>, Why> {
    let v = text.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).find(|v| v["type"] == "spd").ok_or(Why::Silent)?;
    match lhm::Driver::of(&v) {
        (lhm::Driver::Ok, _) => {}
        (lhm::Driver::Missing, _) => return Err(Why::Driver),
        (lhm::Driver::Blocked, error) => return Err(Why::Blocked(error)),
        (lhm::Driver::Unsupported, _) => return Err(Why::Unsupported),
    }
    if v["admin"] != true {
        return Err(Why::Admin);
    }
    let l: Vec<_> = v["modules"].as_array().into_iter().flatten().map(|m| Spd {
        part: m["part"].as_str().unwrap_or_default().trim().into(),
        maker: maker(m["id"].as_str().unwrap_or_default(), m["dram"].as_str().unwrap_or_default()),
        gb: m["gb"].as_f64().map(|g| g as f32),
        stepping: m["stepping"].as_u64().unwrap_or(0) as u8,
    }).collect();
    if l.is_empty() { Err(Why::Silent) } else { Ok(l) }
}
/// By the number of the maker (JEP106, the bit of parity left out); by the name that came with it for the others.
fn maker(id: &str, name: &str) -> String {
    let n = u16::from_str_radix(id, 16).unwrap_or(0) & 0x7f7f;
    match n {
        0x004e => "Samsung",
        0x002d => "SK Hynix",
        0x002c => "Micron",
        0x030b => "Nanya",
        0 | 0x7f7f => "",
        _ => name,
    }.into()
}

static CODES: LazyLock<[Regex; 9]> = LazyLock::new(|| [
    r"^M\d{3}A([1248])([KG])4(\d)([A-Z])[A-Z]", // Samsung DDR4: M378A1K43CB2-CTD
    r"^M\d{3}R\dG\w\d([A-Z])[A-Z]",             // Samsung DDR5: M323R2GA3BB0-CQK
    r"^HMA(\w)\w+?([A-Z][JF]R)",                // Hynix DDR4: HMA81GU6CJR8N-VK
    r"^HMCG(\w)\w([MA])",                       // Hynix DDR5: HMCG78AGBUA081N
    r"^(?:MTA?)?(\d{1,2})ATF(\d+)G64\w*-\w{3}([A-Z])\d", // Micron DDR4: 8ATF1G64AZ-3G2E1
    r"^(?:CT|BL).*\.\w*?(\d{1,2})F([A-Z])",     // Crucial DDR4: CT8G4DFRA32A.C8FE, BL8G32C16U4B.M8FE1
    r"^(?:VER|V)?\.? ?([3458])\.(\d)(\d)$",     // label of Corsair: ver4.31
    r"^04\d{3}[A-Z]([48S])\w(\d)\w([A-Z])$",    // label of G.Skill: 04213X8810B
    r"^DPM([HMS])\d{2}\w\d{2,}$",               // label of Kingston: DPMM16A1823
].map(|r| Regex::new(r).unwrap()));

fn hynix4(r: &str) -> String {
    match r { "A" => "AFR", "B" => "BFR", "C" => "CJR", "D" => "DJR", "J" => "JJR", "M" => "MFR", _ => "" }.into()
}
/// From the part number alone. `size` in bytes.
pub fn of_part(part: &str, size: u64, five: bool) -> Option<Die> {
    let p = part.trim().to_uppercase();
    let get = |n: usize| CODES[n].captures(&p);
    if five {
        if let Some(c) = get(1) {
            return Some(Die::new("Samsung", None, format!("{}-die", &c[1]), Sure::Code));
        }
        if let Some(c) = get(3) {
            return Some(Die::new("SK Hynix", if &c[1] == "M" { 24.0 } else { 16.0 }, format!("{}-die", &c[2]), Sure::Code));
        }
    } else {
        if let Some(c) = get(0) {
            // 1G43 is 8 GB in sixteen chips of 8 bits: 4 Gb each. The other G are of 16 Gb
            let gb = match (&c[1], &c[2], &c[3]) { (_, "K", _) => 8.0, ("1", _, "3") => 4.0, _ => 16.0 };
            return Some(Die::new("Samsung", gb, format!("{}-die", &c[4]), Sure::Code));
        }
        if let Some(c) = get(2) {
            let gb = match &c[1] { "4" => Some(4.0), "8" => Some(8.0), "A" => Some(16.0), _ => None };
            return Some(Die::new("SK Hynix", gb, &c[2], Sure::Code));
        }
        if let Some(c) = get(4) {
            let (chips, depth): (f32, f32) = (c[1].parse().ok()?, c[2].parse().ok()?);
            // the module has 64 bits: its size over the number of chips
            return Some(Die::new("Micron", depth * 64.0 / chips, format!("Rev. {}", &c[3]), Sure::Code));
        }
        if let Some(c) = get(5) {
            let chips: f32 = c[1].parse().ok()?;
            let gb = (size >> 30) as f32 * 8.0 / chips;
            return Some(Die::new("Micron", [4.0, 8.0, 16.0].contains(&gb).then_some(gb), format!("Rev. {}", &c[2]), Sure::Code));
        }
    }
    let (speed, cl) = crate::fps::kit(&p)?;
    let ns = crate::timings::ns(cl?, speed);
    if five {
        // so far only the chips of Hynix go this far
        return (speed >= 6000 && ns <= 10.05 || speed >= 7000).then(|| Die::new("SK Hynix", if matches!(size >> 30, 24 | 48) { 24.0 } else { 16.0 }, "", Sure::Likely));
    }
    // 3200 CL14, 3600 CL15 and the like
    ((3000..=4000).contains(&speed) && ns <= 8.76).then(|| Die::new("Samsung", 8.0, "B-die", Sure::Likely))
}
/// What the person copied from the label. The box takes nothing it does not know.
pub fn of_label(text: &str) -> Option<Die> {
    let p = text.trim().to_uppercase();
    if let Some(c) = CODES[6].captures(&p) {
        let maker = match &c[1] { "3" => "Micron", "4" => "Samsung", "5" => "SK Hynix", _ => "Nanya" };
        let gb = match &c[2] { "1" => Some(2.0), "2" => Some(4.0), "3" => Some(8.0), "4" => Some(16.0), _ => None };
        // Corsair only documents the maker; this is the one revision that everybody agrees on
        return Some(Die::new(maker, gb, if p.ends_with("4.31") { "B-die" } else { "" }, Sure::Code));
    }
    if let Some(c) = CODES[7].captures(&p) {
        let gb = match &c[1] { "4" => 4.0, "8" => 8.0, _ => 16.0 };
        let (maker, rev) = match &c[2] {
            "1" => ("Samsung", format!("{}-die", &c[3])),
            "2" => ("SK Hynix", hynix4(&c[3])),
            "3" => ("Micron", format!("Rev. {}", &c[3])),
            "5" => ("Nanya", format!("Rev. {}", &c[3])),
            _ => return None,
        };
        return Some(Die::new(maker, gb, rev, Sure::Code));
    }
    let c = CODES[8].captures(&p)?;
    Some(Die::new(match &c[1] { "H" => "SK Hynix", "M" => "Micron", _ => "Samsung" }, None, "", Sure::Code))
}
/// A label only speaks for the modules of its own brand.
pub fn label_fits(text: &str, part: &str) -> bool {
    let (text, part) = (text.trim().to_uppercase(), part.trim().to_uppercase());
    let brand: &[&str] = if CODES[6].is_match(&text) { &["CM"] } else if CODES[7].is_match(&text) { &["F4-"] } else { &["K", "HX", "99"] };
    brand.iter().any(|b| part.starts_with(b))
}
/// The best answer for one module: what it says of itself, with the revision from the part number or the speed.
pub fn of(part: &str, size: u64, five: bool, spd: Option<&Spd>) -> Option<Die> {
    let code = of_part(part, size, five);
    let Some(s) = spd.filter(|s| !s.maker.is_empty()) else { return code };
    let mut die = Die::new(&s.maker, s.gb, "", Sure::Read);
    if five && s.stepping.is_ascii_uppercase() {
        // on DDR5 the makers write the letter; on DDR4 they leave it at zero
        die.rev = format!("{}{}", if s.maker == "Micron" { "Rev. " } else { "" }, s.stepping as char) + if s.maker == "Micron" { "" } else { "-die" };
    } else if let Some(c) = code.filter(|c| c.maker == s.maker && (c.gb.is_none() || s.gb.is_none() || c.gb == s.gb)) {
        die.rev = c.rev;
        if c.sure == Sure::Likely && !die.rev.is_empty() {
            die.sure = Sure::Likely;
        }
    }
    Some(die)
}
/// What was read from the `nth` module of this part: the same part may come with other chips. Which slot has which does not
/// matter, only the set of them.
pub fn matching<'a>(part: &str, nth: usize, l: &'a [Spd]) -> Option<&'a Spd> {
    let p = part.trim();
    let mut l = l.iter().filter(|s| !p.is_empty() && s.part.eq_ignore_ascii_case(p));
    let first = l.next();
    if nth == 0 { first } else { l.nth(nth - 1).or(first) }
}
/// Its line in `timings::chips`; 0 is the careful one, for who does not know.
pub fn profile(d: Option<&Die>, five: bool) -> usize {
    let Some(d) = d else { return 0 };
    let gb = d.gb.unwrap_or(0.0) as u32;
    match (five, d.maker.as_str(), d.rev.as_str(), gb) {
        (false, "Samsung", "B-die", 8 | 0) => 1,
        (false, "SK Hynix", "DJR", 8 | 0) => 2,
        (false, "SK Hynix", "CJR" | "AFR", 8 | 0) => 3,
        (false, "Micron", "Rev. E", 8 | 0) | (false, "Micron", "Rev. B", 16) => 4,
        // a 16 Gb chip needs a much longer tRFC
        (false, "Samsung", _, 8) => 5,
        (true, "SK Hynix", "M-die" | "", 24) => 2,
        (true, "SK Hynix", "A-die" | "M-die" | "", 16 | 0) => 1,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timings::chips;

    /// Every line of the table has a chip that leads to it, and a revision nobody checked gets the careful one.
    #[test]
    fn each_line_of_the_table_is_reached() {
        for five in [false, true] {
            let mut seen = std::collections::BTreeSet::new();
            for maker in ["Samsung", "SK Hynix", "Micron", "Nanya", ""] {
                for rev in ["", "A-die", "B-die", "C-die", "M-die", "AFR", "CJR", "DJR", "Rev. B", "Rev. E", "Rev. A"] {
                    for gb in [None, Some(4.0), Some(8.0), Some(16.0), Some(24.0), Some(32.0)] {
                        let p = profile(Some(&Die::new(maker, gb, rev, Sure::Read)), five);
                        assert!(p < chips(five).len(), "{maker} {rev} {gb:?}");
                        seen.insert(p);
                    }
                }
            }
            assert_eq!(seen.len(), chips(five).len());
        }
        assert_eq!(profile(Some(&Die::new("SK Hynix", 16.0, "B-die", Sure::Read)), true), 0);
    }

    #[test]
    fn the_part_number_tells_when_it_has_it() {
        const G: u64 = 1 << 30;
        let name = |part: &str, size, five| of_part(part, size * G, five).map(|d| format!("{} {} {:?} {:?}", d.maker, d.rev, d.gb.unwrap_or(0.0), d.sure));
        for (part, size, five, want) in [
            ("M378A1K43CB2-CTD", 8, false, Some("Samsung C-die 8.0 Code")),
            ("M471A2K43BB1-CRC ", 16, false, Some("Samsung B-die 8.0 Code")),
            ("M378A1G43EB1-CRC", 8, false, Some("Samsung E-die 4.0 Code")),
            ("M378A2G43AB3-CWE", 16, false, Some("Samsung A-die 16.0 Code")),
            ("HMA81GU6CJR8N-VK", 8, false, Some("SK Hynix CJR 8.0 Code")),
            ("HMAA1GU6CJR6N-XN", 8, false, Some("SK Hynix CJR 16.0 Code")),
            ("8ATF1G64AZ-3G2E1", 8, false, Some("Micron Rev. E 8.0 Code")),
            ("MTA8ATF2G64AZ-3G2B1", 16, false, Some("Micron Rev. B 16.0 Code")),
            ("BL8G32C16U4B.M8FE1", 8, false, Some("Micron Rev. E 8.0 Code")),
            ("CT16G4DFD8266.C16FE", 16, false, Some("Micron Rev. E 8.0 Code")),
            ("F4-3200C14D-16GTZ", 8, false, Some("Samsung B-die 8.0 Likely")),
            ("F4-3600C16D-16GTZNC", 8, false, None),
            ("CMK16GX4M2A2400C16", 8, false, None),
            ("KHX2400C15/8G", 8, false, None),
            ("M323R2GA3BB0-CQK", 16, true, Some("Samsung B-die 0.0 Code")),
            ("HMCG78AGBUA081N", 16, true, Some("SK Hynix A-die 16.0 Code")),
            ("HMCG66MEBUA081N", 8, true, Some("SK Hynix M-die 16.0 Code")),
            ("F5-6000J3038F16G", 16, true, Some("SK Hynix  16.0 Likely")),
            ("F5-6000J3636F16G", 16, true, None),
            ("CMK32GX5M2B5600C36", 16, true, None),
        ] {
            assert_eq!(name(part, size, five).as_deref(), want, "{part}");
        }
    }
    #[test]
    fn a_label_says_the_chip() {
        let get = |s: &str| of_label(s).map(|d| (d.maker, d.rev, d.gb));
        let want = |m: &str, r: &str, g: Option<f32>| Some((m.to_string(), r.to_string(), g));
        assert_eq!(get("ver4.31"), want("Samsung", "B-die", Some(8.0)));
        assert_eq!(get(" v5.32 "), want("SK Hynix", "", Some(8.0)));
        assert_eq!(get("04213X8810B"), want("Samsung", "B-die", Some(8.0)));
        assert_eq!(get("04213x8820d"), want("SK Hynix", "DJR", Some(8.0)));
        assert_eq!(get("DPMM16A1823"), want("Micron", "", None));
        assert!(label_fits("ver4.31", "CMK16GX4M2A2400C16") && !label_fits("ver4.31", "KHX2400C15/8G") && label_fits("DPMM16A1823", "KHX2400C15/8G") && label_fits("04213X8810B", "F4-3200C14"));
        for no in ["", "4", "ver9.31", "F4-3200C14", "14.311", "04213X8890B"] {
            assert_eq!(get(no), None, "{no}");
        }
    }
    #[test]
    fn the_module_says_the_maker_and_the_code_the_revision() {
        let read = parse("x\n{\"type\":\"spd\",\"pawnio\":true,\"admin\":true,\"modules\":[{\"at\":80,\"kind\":\"DDR4\",\"part\":\"CMK16GX4M2A2400C16\",\"dram\":\"Hynix\",\"id\":\"80AD\",\"gb\":8,\"stepping\":0},{\"at\":81,\"kind\":\"DDR4\",\"part\":\"F4-3200C14-8GTZ\",\"dram\":\"Samsung\",\"id\":\"80CE\",\"gb\":8,\"stepping\":0},{\"at\":82,\"part\":\"N\",\"dram\":\"Nanya Technology\",\"id\":\"830B\",\"gb\":8,\"stepping\":255}]}\n").unwrap();
        let die = |part: &str| of(part, 8 << 30, false, matching(part, 0, &read)).unwrap();
        let (a, b) = (die("CMK16GX4M2A2400C16 "), die("F4-3200C14-8GTZ"));
        assert_eq!((a.maker.as_str(), a.rev.as_str(), a.gb, a.sure), ("SK Hynix", "", Some(8.0), Sure::Read));
        assert_eq!((b.rev.as_str(), b.sure), ("B-die", Sure::Likely));
        assert_eq!(die("N").maker, "Nanya");
        let two = ["Samsung", "SK Hynix"].map(|m| Spd { part: "K".into(), maker: m.into(), ..Default::default() });
        assert_eq!([0, 1, 2].map(|n| matching("k ", n, &two).unwrap().maker.as_str()), ["Samsung", "SK Hynix", "Samsung"]);
        // DDR5: the letter is in the module
        let five = Spd { part: "X".into(), maker: "SK Hynix".into(), gb: Some(16.0), stepping: b'M' };
        assert_eq!(of("X", 16 << 30, true, Some(&five)).unwrap().rev, "M-die");
        assert_eq!(of("X", 16 << 30, true, Some(&Spd { maker: "Micron".into(), stepping: b'G', ..five.clone() })).unwrap().rev, "Rev. G");
        // the kit was sold with one chip and came with another
        assert_eq!(of("F4-3200C14-8GTZ", 8 << 30, false, Some(&Spd { maker: "SK Hynix".into(), ..five })).unwrap().rev, "");
        assert_eq!(parse(r#"{"type":"spd","pawnio":false,"admin":true,"modules":[]}"#), Err(Why::Driver));
        assert_eq!(parse(r#"{"type":"spd","pawnio":true,"admin":false,"modules":[]}"#), Err(Why::Admin));
        assert_eq!(parse(r#"{"type":"spd","pawnio":true,"admin":true,"modules":[]}"#), Err(Why::Silent));
        for (said, want) in [("missing", Why::Driver), ("blocked", Why::Blocked(Some(1275))), ("unsupported", Why::Unsupported)] {
            assert_eq!(parse(&format!(r#"{{"type":"spd","pawnio":true,"admin":true,"driver":"{said}","driverError":1275,"modules":[]}}"#)), Err(want), "{said}");
        }
        assert_eq!(parse(r#"{"type":"spd","pawnio":false,"admin":true,"driver":"ok","modules":[]}"#), Err(Why::Silent));
        assert_eq!(parse(""), Err(Why::Silent));
    }
    #[test]
    fn each_chip_gets_its_own_numbers() {
        let of = |m: &str, r: &str, gb: f32, five| chips(five)[profile(Some(&Die::new(m, gb, r, Sure::Read)), five)].name[1];
        assert_eq!(of("Samsung", "B-die", 8.0, false), "Samsung B-die (8 Gb)");
        assert_eq!(of("Samsung", "C-die", 8.0, false), "Samsung, other than B-die (8 Gb)");
        assert_eq!(of("Samsung", "B-die", 16.0, false), "I do not know", "the 16 Gb one shares only the letter");
        assert_eq!(of("SK Hynix", "CJR", 16.0, false), "I do not know");
        assert_eq!(of("SK Hynix", "DJR", 8.0, false), "Hynix DJR (8 Gb)");
        assert_eq!(of("Micron", "Rev. B", 8.0, false), "I do not know", "the 8 Gb Rev. B is not the good one");
        assert_eq!(of("Nanya", "", 8.0, false), "I do not know");
        assert_eq!(of("SK Hynix", "M-die", 24.0, true), "Hynix M-die (24 Gb)");
        assert_eq!(of("SK Hynix", "", 16.0, true), "Hynix A-die or M-die (16 Gb)");
        assert_eq!((profile(None, true), chips(false).len(), chips(true).len()), (0, 6, 3));
    }
}
