//! Certified efficiency of a power supply, from the public list of the 80 PLUS program (CLEAResult). The list may not be
//! redistributed, so it is downloaded when the user searches and kept only on this PC. Not a documented service: when
//! the format changes this fails, it never makes numbers up.
use crate::fsx::{Res, fail, now_ms};
use dh_core::{settings, web};
use serde::{Deserialize, Serialize};
use std::sync::atomic::AtomicBool;

const URL: &str = "https://www.clearesult.com/80plus/sites/80plus/files/manufacturer_json/manufacturer_details.json";
const FILE: &str = "psu-catalog";
const MONTH: i64 = 30 * 24 * 3600 * 1000;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub id: String,
    pub brand: String,
    pub model: String,
    pub watts: u32,
    pub rating: String,
    /// "115" or "230"; `server` marks the redundant (not desktop) 230 V category.
    pub voltage: String,
    pub server: bool,
    pub curve: [f64; 4],
    pub approx10: bool,
    /// yyyymmdd
    pub certified: String,
}
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Catalog {
    pub at: i64,
    pub items: Vec<Entry>,
    /// The list could not be renewed.
    #[serde(skip)]
    pub old: bool,
}

fn percent(v: &serde_json::Value) -> Option<f64> {
    let s = v.as_str().map(str::to_string).or_else(|| v.is_number().then(|| v.to_string()))?;
    s.trim().trim_end_matches('%').trim().parse::<f64>().ok().filter(|x| (40.0..=99.9).contains(x))
}
fn entry(id: &str, r: &serde_json::Value) -> Option<Entry> {
    let text = |k: &str, max: usize| r[k].as_str().map(|s| s.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|s| !s.is_empty() && s.len() <= max && !s.chars().any(char::is_control));
    let (voltage, server) = match r["field_product_type"].as_str()?.trim() {
        "115V Internal" => ("115", false),
        "230V EU Internal" => ("230", false),
        "230V Internal" => ("230", true),
        _ => return None, // industrial, DC, 277 V and so on
    };
    let watts = r["field_wattage_value"].as_str().map(str::trim).map(str::to_string).unwrap_or_else(|| r["field_wattage_value"].to_string()).parse::<u32>().ok().filter(|w| (100..=5000).contains(w))?;
    let [e20, e50, e100] = ["field_20_percent", "field_50_percent", "field_100_percent"].map(|k| percent(&r[k]));
    let (e10, e20) = (percent(&r["field_10_percent"]), e20?);
    let d: Vec<&str> = r["field_date_certified"].as_str().unwrap_or("").trim().split('/').collect();
    Some(Entry {
        id: format!("80plus:{}", id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(20).collect::<String>()),
        brand: text("field_manufacturer_name", 80)?,
        model: text("field_modal_number", 120).or_else(|| text("field_model_number", 120))?,
        watts,
        rating: text("field_certificate_rating", 20)?,
        voltage: voltage.into(),
        server,
        curve: [e10.unwrap_or((e20 - 5.0).max(50.0)), e20, e50?, e100?],
        approx10: e10.is_none(),
        certified: if let [m, d, y] = d[..] { format!("{y}{m}{d}") } else { String::new() },
    })
}
pub fn parse(json: &[u8]) -> Res<Vec<Entry>> {
    let bad = || fail("A lista do 80 PLUS veio num formato que o app não reconhece. Nenhum dado foi usado.", "The 80 PLUS list came in a format the app does not recognize. No data was used.");
    let v: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(json).map_err(|_| bad())?;
    let l: Vec<Entry> = v.iter().take(60_000).filter_map(|(k, r)| entry(k, r)).collect();
    // a changed format leaves almost nothing readable: no list is better than a nearly empty one
    if l.is_empty() || l.len() < 50.min(v.len() / 2) { Err(bad()) } else { Ok(l) }
}

fn key(s: &str) -> String {
    s.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}
/// Units with every word of the query, each with the data for this mains voltage. `true`: only certified at the other one.
pub fn search(items: &[Entry], query: &str, mains: &str) -> Vec<(Entry, bool)> {
    let words: Vec<String> = key(query).split(' ').filter(|w| !w.is_empty()).map(str::to_string).collect();
    if words.iter().map(String::len).sum::<usize>() < 2 {
        return vec![];
    }
    let mut best: std::collections::BTreeMap<(String, String, u32), &Entry> = Default::default();
    let rank = |e: &Entry| (e.voltage == mains, !e.server, e.certified.clone());
    for e in items {
        let hay = key(&format!("{} {} {}w", e.brand, e.model, e.watts));
        if words.iter().all(|w| hay.contains(w)) {
            let b = best.entry((key(&e.brand), key(&e.model), e.watts)).or_insert(e);
            if rank(e) > rank(b) {
                *b = e;
            }
        }
    }
    best.into_values().map(|e| (e.clone(), e.voltage != mains)).collect()
}

/// The kept list, renewed once a month. Runs on a job.
pub fn catalog() -> Res<Catalog> {
    let mut c: Catalog = settings::load(FILE);
    if !c.items.is_empty() && now_ms() - c.at < MONTH {
        return Ok(c);
    }
    let tmp = settings::data_dir().join(format!("{FILE}-{}.tmp", std::process::id()));
    let fresh = web::download(URL, &tmp, None, 40 << 20, &AtomicBool::new(false), |_, _| {})
        .map_err(|e| fail("Não foi possível baixar a lista do 80 PLUS. Verifique a conexão e tente de novo.", "The 80 PLUS list could not be downloaded. Check the connection and try again.").with(e))
        .and_then(|()| parse(&std::fs::read(&tmp)?));
    let _ = std::fs::remove_file(&tmp);
    match fresh {
        Ok(items) => {
            c = Catalog { at: now_ms(), items, old: false };
            let _ = settings::save(FILE, &c); // only a cache: without it the next search downloads again
        }
        Err(e) if c.items.is_empty() => return Err(e),
        Err(_) => c.old = true,
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn list_and_search() {
        let r = |kind: &str, e10: &str, date: &str| serde_json::json!({"field_manufacturer_name":"Corsair ","field_modal_number":"RM850x","field_wattage_value":"850","field_certificate_rating":"Gold","field_product_type":kind,"field_10_percent":e10,"field_20_percent":"90.1%","field_50_percent":"91%","field_100_percent":"88.5%","field_date_certified":date});
        let v = serde_json::json!({"1": r("115V Internal","-","01/02/2020"), "2": r("230V EU Internal","88%","01/02/2020"), "3": r("115V Internal","86%","01/02/2023"), "4": r("277V","86%","")});
        let l = parse(v.to_string().as_bytes()).unwrap();
        assert_eq!(l.len(), 3);
        let one = |m| search(&l, "corsair 850W", m).remove(0);
        assert_eq!((one("115").0.id, one("115").0.approx10), ("80plus:3".into(), false));
        assert_eq!(one("230").0.curve, [88.0, 90.1, 91.0, 88.5]);
        assert!(!one("230").1 && l[0].approx10 && l[0].curve[0] == 85.1);
        assert!(search(&l[..1], "rm850x", "230")[0].1);
        assert!(search(&l, "c", "115").is_empty() && search(&l, "seasonic", "115").is_empty());
        assert!(parse(b"[]").is_err() && parse(br#"{"a":{"b":1}}"#).is_err());
    }
    #[test]
    #[ignore = "network"]
    fn real_list() {
        let f = crate::fsx::temp("psu").join("l.json");
        web::download(URL, &f, None, 40 << 20, &AtomicBool::new(false), |_, _| {}).unwrap();
        let l = parse(&std::fs::read(&f).unwrap()).unwrap();
        println!("{} units, {:?}", l.len(), search(&l, "corsair rm850x", "230").first());
        assert!(l.len() > 5000);
        std::fs::remove_dir_all(f.parent().unwrap()).unwrap();
    }
}
