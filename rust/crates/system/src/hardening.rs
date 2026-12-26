//! Windows protections that come turned off: what is on now, turning them on, and putting back exactly what was there.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use winreg::RegKey;
use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE, REG_DWORD, REG_SZ};

/// Attack surface reduction rules. Left out on purpose: the ones that often block legitimate programs (file age and
/// prevalence, PSExec and WMI, Safe Mode, copied system tools).
const ASR: [&str; 14] = [
    "56a863a9-875e-4185-98a7-b882c64b5ce5", "9e6c4e1f-7d60-472f-ba1a-a39ef669e4b2", "e6db77e5-3df2-4cf1-b95a-636979351e5b", "be9ba2d9-53ea-4cdc-84e5-9b1eeee46550", "d4f940ab-401b-4efc-aadc-ad5f3c50688a",
    "3b576869-a4ec-4529-8536-b80a7769e899", "75668c1f-73b5-4cf0-bb93-3ecf5cb7cc84", "92e97fa1-2edf-4476-bdd6-9dd0b4dddc7b", "26190899-1602-49e8-8b27-eb1d0a1ce869", "7674ba52-37eb-4a4f-a9a1-f0f9a1619a2c",
    "d3e037e1-3eb8-44c8-a917-57927947596d", "5beb7efe-fd9a-4556-801d-275e5ffc04cc", "b2b3f03d-6a65-4f7b-a9c7-1c7ef74a9ba4", "c1db55ab-c21a-4637-bb3f-a12568109d35",
];
const NETBT: &str = r"SYSTEM\CurrentControlSet\Services\NetBT\Parameters\Interfaces";

pub struct Item {
    pub id: &'static str,
    pub defender: bool,
    pub reboot: bool,
    pub warn: bool,
}
const fn item(id: &'static str, defender: bool, reboot: bool, warn: bool) -> Item {
    Item { id, defender, reboot, warn }
}
pub const ITEMS: [Item; 8] = [
    item("asr", true, false, false),
    item("pua", true, false, false),
    item("cfa", true, false, true),
    item("smartscreen", false, false, false),
    item("smb1", false, true, false),
    item("llmnrNetbios", false, false, false),
    item("psLogging", false, false, false),
    item("rdpOff", false, false, true),
];

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(untagged)]
pub enum Data {
    Number(u32),
    Text(String),
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Saved {
    path: String,
    name: String,
    /// None: the value did not exist.
    old: Option<Data>,
    key_existed: bool,
    /// The highest key that did not exist either.
    #[serde(default)]
    made: String,
}

fn first_missing(root: &RegKey, path: &str) -> String {
    let ends = path.match_indices('\\').map(|x| x.0).chain([path.len()]);
    ends.map(|i| &path[..i]).find(|p| root.open_subkey_with_flags(p, KEY_READ).is_err()).unwrap_or_default().into()
}

/// What an item found before changing it.
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Snapshot {
    pub at: i64,
    registry: Vec<Saved>,
    asr: Vec<(String, u8)>,
    number: Option<u8>,
    smb_server: Option<bool>,
    smb_feature: bool,
}

pub fn snapshots() -> BTreeMap<String, Snapshot> {
    dh_core::settings::load("hardening")
}

type Wanted = Vec<(String, &'static str, Data)>;

fn wanted(root: &RegKey, id: &str) -> Wanted {
    let one = |p: &str, n, v| vec![(p.to_string(), n, Data::Number(v))];
    match id {
        "smartscreen" => vec![
            (r"SOFTWARE\Policies\Microsoft\Windows\System".into(), "EnableSmartScreen", Data::Number(1)),
            (r"SOFTWARE\Policies\Microsoft\Windows\System".into(), "ShellSmartScreenLevel", Data::Text("Warn".into())),
            (r"SOFTWARE\Policies\Microsoft\Edge".into(), "SmartScreenEnabled", Data::Number(1)),
        ],
        "psLogging" => one(r"SOFTWARE\Policies\Microsoft\Windows\PowerShell\ScriptBlockLogging", "EnableScriptBlockLogging", 1),
        "rdpOff" => one(r"SYSTEM\CurrentControlSet\Control\Terminal Server", "fDenyTSConnections", 1),
        "llmnrNetbios" => {
            let mut v = one(r"SOFTWARE\Policies\Microsoft\Windows NT\DNSClient", "EnableMulticast", 0);
            let k = root.open_subkey_with_flags(NETBT, KEY_READ);
            v.extend(k.iter().flat_map(|k| k.enum_keys().flatten()).map(|n| (format!(r"{NETBT}\{n}"), "NetbiosOptions", Data::Number(2))));
            v
        }
        _ => vec![],
    }
}

fn get(root: &RegKey, path: &str, name: &str) -> Option<Data> {
    let k = root.open_subkey_with_flags(path, KEY_READ).ok()?;
    let r = k.get_raw_value(name).ok()?;
    match r.vtype {
        REG_DWORD => k.get_value(name).ok().map(Data::Number),
        REG_SZ => k.get_value(name).ok().map(Data::Text),
        _ => None,
    }
}

fn read(root: &RegKey, w: &Wanted) -> Vec<Saved> {
    w.iter().map(|(p, n, _)| Saved { path: p.clone(), name: (*n).into(), old: get(root, p, n), key_existed: root.open_subkey_with_flags(p, KEY_READ).is_ok(), made: first_missing(root, p) }).collect()
}

fn missing(w: &Wanted, kept: &[Saved]) -> Wanted {
    w.iter().filter(|(p, n, _)| !kept.iter().any(|s| s.path.eq_ignore_ascii_case(p) && s.name.eq_ignore_ascii_case(n))).cloned().collect()
}

/// A value that is there but cannot be kept (no access, another type): undoing would delete it.
fn unreadable(root: &RegKey, w: &Wanted) -> Option<String> {
    w.iter().find(|(p, n, _)| {
        let there = match root.open_subkey_with_flags(p, KEY_READ) {
            Ok(k) => !k.get_raw_value(n).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound),
            Err(e) => e.kind() != std::io::ErrorKind::NotFound,
        };
        there && get(root, p, n).is_none()
    }).map(|(p, n, _)| format!(r"{p}\{n}"))
}

fn set(root: &RegKey, path: &str, name: &str, d: &Data) -> std::io::Result<()> {
    let (k, _) = root.create_subkey_with_flags(path, KEY_READ | KEY_WRITE)?;
    match d {
        Data::Number(n) => k.set_value(name, n),
        Data::Text(t) => k.set_value(name, t),
    }
}

/// Puts values back. Only those the item owns: an edited file must not become a write anywhere in the registry.
fn put_back(root: &RegKey, w: &Wanted, saved: &[Saved]) -> std::io::Result<()> {
    for s in saved.iter().filter(|s| w.iter().any(|(p, n, _)| p.eq_ignore_ascii_case(&s.path) && *n == s.name)) {
        if let Some(d) = &s.old {
            set(root, &s.path, &s.name, d)?;
            continue;
        }
        let empty = match root.open_subkey_with_flags(&s.path, KEY_READ | KEY_WRITE) {
            Ok(k) => {
                match k.delete_value(&s.name) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                    _ => {}
                }
                k.enum_values().next().is_none() && k.enum_keys().next().is_none()
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if empty && !s.key_existed {
            root.delete_subkey(&s.path)?;
            // and the empty keys DarkHub had to create above it
            let mut up = s.path.as_str();
            while !s.made.is_empty() && up.len() > s.made.len() {
                up = up.rsplit_once('\\').map_or("", |x| x.0);
                match root.open_subkey_with_flags(up, KEY_READ) {
                    Ok(k) if k.enum_values().next().is_none() && k.enum_keys().next().is_none() => root.delete_subkey(up)?,
                    _ => break,
                }
            }
        }
    }
    Ok(())
}

/// The same for the screen, and for the first moment of the next time: Windows takes seconds to say it.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default)]
pub struct Look {
    pub defender: bool,
    on: BTreeMap<String, Option<bool>>,
    pub asr: String,
    /// Items with something to put back.
    pub kept: Vec<String>,
}
const LAST: &str = "cache/hardening";

impl Look {
    /// How it was the last time it was read; `None` before the first one.
    pub fn last() -> Option<Self> {
        dh_core::settings::load(LAST)
    }
    pub fn of(s: &Status) -> Self {
        let l = Self { defender: s.defender, on: s.on.iter().map(|(k, v)| (k.to_string(), *v)).collect(), asr: s.asr.into(), kept: snapshots().into_keys().collect() };
        let _ = dh_core::settings::save(LAST, &l); // without it the next time only starts empty
        l
    }
    pub fn on(&self, id: &str) -> Option<bool> {
        self.on.get(id).copied().flatten()
    }
    /// The ones that get in nobody's way and that this PC can have.
    pub fn essentials(&self) -> impl Iterator<Item = &'static Item> {
        ITEMS.iter().filter(|i| !i.warn && (self.defender || !i.defender))
    }
    /// The ones of them that are off. What could not be read counts as off: nothing says it is there.
    pub fn missing(&self) -> Vec<&'static Item> {
        self.essentials().filter(|i| self.on(i.id) != Some(true)).collect()
    }
}

pub struct Status {
    pub defender: bool,
    /// Applied, by item; None when it could not be read.
    pub on: BTreeMap<&'static str, Option<bool>>,
    /// "block", "audit", "partial" or "off".
    pub asr: &'static str,
    raw: Value,
}

fn asr_rules(v: &Value) -> Vec<(String, u8)> {
    let ids = crate::list(&v["ids"]);
    let acts = crate::list(&v["actions"]);
    ids.iter().zip(&acts).filter_map(|(i, a)| Some((i.as_str()?.to_lowercase(), u8::try_from(a.as_u64()?).ok()?))).collect()
}

fn asr_mode(rules: &[(String, u8)]) -> &'static str {
    let n = |a| ASR.iter().filter(|id| rules.iter().any(|(i, x)| i == *id && *x == a)).count();
    match (n(1), n(2)) {
        (b, _) if b == ASR.len() => "block",
        (_, a) if a == ASR.len() => "audit",
        (0, 0) => "off",
        _ => "partial",
    }
}

fn judge(v: Value, root: &RegKey) -> Status {
    let defender = v["available"] == true && match crate::text(&v, "mode") {
        "" => v["antivirus"] == true,
        m => m.eq_ignore_ascii_case("normal"),
    };
    let asr = asr_mode(&asr_rules(&v));
    let starts = |service: &str| root.open_subkey_with_flags(format!(r"SYSTEM\CurrentControlSet\Services\{service}"), KEY_READ).ok().and_then(|k| k.get_value::<u32, _>("Start").ok());
    let client = starts("mrxsmb10").is_some_and(|s| s != 4);
    // with the service that shares folders switched off nothing answers, SMB1 neither
    let server = v["smbServer"].as_bool().or((starts("LanmanServer") == Some(4)).then_some(false));
    let on = ITEMS.iter().map(|i| {
        let r = match i.id {
            "asr" => defender.then_some(asr == "block"),
            "pua" | "cfa" => v[i.id].as_i64().filter(|_| defender).map(|x| x == 1),
            // the feature can only be read as administrator; the driver's start type says the same
            "smb1" => server.map(|s| !s && !client && v["smbFeature"] != "Enabled").or(client.then_some(false)),
            id => Some(wanted(root, id).iter().all(|(p, n, d)| get(root, p, n).as_ref() == Some(d))),
        };
        (i.id, r)
    }).collect();
    Status { defender, on, asr, raw: v }
}

pub fn status() -> Result<Status, String> {
    crate::ps_json(&["defender"], &Value::Null, 90).map(|v| judge(v, &RegKey::predef(HKEY_LOCAL_MACHINE)))
}

/// Turns an item on. The state before the first change is kept for `restore`.
pub fn apply(id: &'static str, block: bool) -> Result<Status, String> {
    if !dh_core::sys::elevated() {
        return Err("administrator".into());
    }
    change(&status()?, id, block)?;
    let after = status()?;
    worked(&after, id, block).map(|()| after)
}

/// Turns several on and reads Windows only before and after: what happened to each one, and how it all is now.
#[allow(clippy::type_complexity)]
pub fn apply_all(ids: &[&'static str], say: impl Fn(&'static str)) -> Result<(Vec<(&'static str, Result<(), String>)>, Status), String> {
    if !dh_core::sys::elevated() {
        return Err("administrator".into());
    }
    let st = status()?;
    let done: Vec<_> = ids.iter().map(|id| {
        say(id);
        (*id, change(&st, id, true))
    }).collect();
    let after = status()?;
    Ok((done.into_iter().map(|(id, r)| (id, r.and_then(|()| worked(&after, id, true)))).collect(), after))
}

/// What Windows says after the change is what counts.
fn worked(after: &Status, id: &str, block: bool) -> Result<(), String> {
    // a removed Windows feature only leaves after a restart
    let reboot = ITEMS.iter().any(|i| i.id == id && i.reboot);
    let audit = id == "asr" && !block && after.asr == "audit"; // what was asked, though it protects nothing
    if after.on[id] == Some(true) || audit || reboot { Ok(()) } else { Err("not-effective".into()) }
}

/// `st`: how it is now.
fn change(st: &Status, id: &'static str, block: bool) -> Result<(), String> {
    let i = ITEMS.iter().find(|i| i.id == id).ok_or("unknown")?;
    let root = RegKey::predef(HKEY_LOCAL_MACHINE);
    if i.defender && !st.defender {
        return Err("defender-inactive".into());
    }
    let w = wanted(&root, id);
    let mut all = snapshots();
    if !all.contains_key(id) {
        // without the old value there is no way back
        if let Some(v) = unreadable(&root, &w) {
            return Err(v);
        }
        if matches!(id, "pua" | "cfa") && st.raw[id].as_u64().is_none() {
            return Err(id.into());
        }
        let snap = Snapshot {
            at: crate::now(),
            registry: read(&root, &w),
            asr: if id == "asr" { asr_rules(&st.raw) } else { vec![] },
            number: st.raw[id].as_u64().and_then(|n| u8::try_from(n).ok()),
            smb_server: st.raw["smbServer"].as_bool(),
            smb_feature: st.raw["smbFeature"] == "Enabled",
        };
        all.insert(id.into(), snap);
        dh_core::settings::save("hardening", &all).map_err(|e| e.to_string())?;
    } else if let Some(s) = all.get_mut(id) {
        // a network card added since then
        let new = missing(&w, &s.registry);
        if !new.is_empty() {
            if let Some(v) = unreadable(&root, &new) {
                return Err(v);
            }
            s.registry.extend(read(&root, &new));
            dh_core::settings::save("hardening", &all).map_err(|e| e.to_string())?;
        }
    }
    match id {
        "asr" => crate::ps(&["asrSet"], &json!({ "ids": ASR, "actions": vec![if block { 1 } else { 2 }; ASR.len()], "remove": [] }), 120).map(|_| ())?,
        "pua" => crate::ps(&["puaSet"], &json!({ "value": 1 }), 120).map(|_| ())?,
        "cfa" => crate::ps(&["cfaSet"], &json!({ "value": 1 }), 120).map(|_| ())?,
        "smb1" => crate::ps(&["smbSet"], &json!({ "server": st.raw["smbServer"].as_bool().map(|_| false), "feature": (st.raw["smbFeature"] == "Enabled").then_some(false) }), 900).map(|_| ())?,
        _ => {
            for (p, n, d) in &w {
                set(&root, p, n, d).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

pub fn restore(id: &'static str) -> Result<Status, String> {
    if !dh_core::sys::elevated() {
        return Err("administrator".into());
    }
    let mut all = snapshots();
    let s = all.get(id).cloned().ok_or("no-snapshot")?;
    let root = RegKey::predef(HKEY_LOCAL_MACHINE);
    match id {
        "asr" => {
            let (ids, remove): (Vec<&str>, Vec<&str>) = ASR.iter().partition(|r| s.asr.iter().any(|(i, a)| i == *r && [0, 1, 2, 6].contains(a)));
            let acts: Vec<u8> = ids.iter().filter_map(|r| s.asr.iter().find(|(i, _)| i == r).map(|x| x.1)).collect();
            crate::ps(&["asrSet"], &json!({ "ids": ids, "actions": acts, "remove": remove }), 120)?;
        }
        "pua" | "cfa" => {
            let n = s.number.filter(|n| *n <= if id == "pua" { 2 } else { 6 }).ok_or("no-snapshot")?;
            crate::ps(&[if id == "pua" { "puaSet" } else { "cfaSet" }], &json!({ "value": n }), 120)?;
        }
        "smb1" => {
            crate::ps(&["smbSet"], &json!({ "server": s.smb_server, "feature": s.smb_feature.then_some(true) }), 900)?;
        }
        _ => put_back(&root, &wanted(&root, id), &s.registry).map_err(|e| e.to_string())?,
    }
    all.remove(id);
    dh_core::settings::save("hardening", &all).map_err(|e| e.to_string())?;
    status()
}

#[cfg(test)]
mod tests {
    use super::*;
    use winreg::enums::HKEY_CURRENT_USER;
    #[test]
    fn registry_comes_back_exactly() {
        let base = format!(r"Software\DarkHubNativeTest{}h", std::process::id());
        let hk = RegKey::predef(HKEY_CURRENT_USER);
        let (root, _) = hk.create_subkey(&base).unwrap();
        root.create_subkey(format!(r"{NETBT}\Tcpip_{{x}}")).unwrap().0.set_value("NetbiosOptions", &0u32).unwrap();
        for id in ["smartscreen", "psLogging", "rdpOff", "llmnrNetbios"] {
            let w = wanted(&root, id);
            let before = read(&root, &w);
            for (p, n, d) in &w {
                set(&root, p, n, d).unwrap();
            }
            assert!(w.iter().all(|(p, n, d)| get(&root, p, n).as_ref() == Some(d)));
            let mut edited = before.clone();
            edited.push(Saved { path: "SOFTWARE\\Evil".into(), name: "x".into(), old: Some(Data::Number(1)), key_existed: false, made: String::new() });
            put_back(&root, &w, &edited).unwrap();
            assert_eq!(read(&root, &w), before, "{id}"); // the keys above it too
            assert!(get(&root, "SOFTWARE\\Evil", "x").is_none());
        }
        let w = wanted(&root, "llmnrNetbios");
        let kept = read(&root, &w);
        root.create_subkey(format!(r"{NETBT}\Tcpip_{{new}}")).unwrap();
        let new = missing(&wanted(&root, "llmnrNetbios"), &kept);
        assert!(new.len() == 1 && new[0].0.ends_with("{new}") && missing(&w, &kept).is_empty());
        let w = wanted(&root, "psLogging");
        assert_eq!(unreadable(&root, &w), None);
        root.create_subkey(&w[0].0).unwrap().0.set_raw_value(w[0].1, &winreg::RegValue { vtype: winreg::enums::REG_BINARY, bytes: vec![1u8, 2].into() }).unwrap();
        assert!(unreadable(&root, &w).is_some());
        assert_eq!(get(&root, &format!(r"{NETBT}\Tcpip_{{x}}"), "NetbiosOptions"), Some(Data::Number(0)));
        hk.delete_subkey_all(&base).unwrap();
    }
    #[test]
    fn judges_defender() {
        let root = RegKey::predef(HKEY_CURRENT_USER);
        let v = |mode: &str, a: u8| json!({ "available": true, "mode": mode, "ids": ASR, "actions": vec![a; ASR.len()], "pua": 1, "cfa": 0, "smbServer": false });
        let s = judge(v("Normal", 1), &root);
        assert_eq!((s.asr, s.on["asr"], s.on["pua"], s.on["cfa"], s.on["smb1"]), ("block", Some(true), Some(true), Some(false), Some(true)));
        let s = judge(v("Normal", 2), &root);
        assert_eq!((s.asr, s.on["asr"]), ("audit", Some(false)), "auditing blocks nothing");
        let s = judge(v("Passive Mode", 2), &root);
        assert_eq!((s.defender, s.on["asr"], s.asr), (false, None, "audit"));
        assert_eq!(asr_mode(&[(ASR[0].into(), 1)]), "partial");
    }
    #[test]
    fn what_this_pc_cannot_have_does_not_count() {
        let look = |defender, on: &[&str]| Look { defender, on: ITEMS.iter().map(|i| (i.id.to_string(), Some(on.contains(&i.id)))).collect(), ..Default::default() };
        let l = look(true, &["pua", "smb1"]);
        assert_eq!((l.essentials().count(), l.missing().len()), (6, 4));
        let l = look(false, &["smartscreen", "smb1", "llmnrNetbios", "psLogging"]);
        assert_eq!((l.essentials().count(), l.missing().len()), (4, 0), "the ones of Defender are out");
        // not read is not on
        assert_eq!(Look::default().missing().len(), 4);
        // the ones that may get in the way are never among them
        assert!(ITEMS.iter().filter(|i| i.warn).all(|w| !look(true, &[]).missing().iter().any(|m| m.id == w.id)));
    }
}
