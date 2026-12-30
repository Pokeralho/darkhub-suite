//! Packages that the Electron edition installed, with what it takes to put back what they changed. Its files are only
//! read, and are data anybody could have edited: a package passes the same rules as a new one, and only values that the
//! package itself declares come along.
use super::model::{self, BUILTINS, Step};
use super::{Hub, Record, Undo};
use crate::{Say, lock, say};
use dh_core::settings;
use dh_optimizer::engine::{Entry, Setting, State, Val};
use serde_json::{Value, json};
use std::path::Path;
use sysops_core::{reg, values};

const SERVICES: &str = r"HKLM\SYSTEM\CurrentControlSet\Services\";
const PSCHED: &str = r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Psched";

fn read(f: &Path) -> Value {
    std::fs::read(f).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}
fn list<'a>(v: &'a Value, k: &str) -> impl DoubleEndedIterator<Item = &'a Value> {
    v[k].as_array().into_iter().flatten()
}
fn piece(p: impl Into<String>, prev: impl Into<String>) -> Undo {
    Undo::Set { on: Setting::Piece(p.into()), prev: Some(Val::Text(prev.into())), made: None }
}
/// A value as Electron wrote it down. `None`: not understood.
fn value(e: &Value) -> Option<Option<Val>> {
    if e["unknown"] == true {
        return None;
    }
    if e["existed"] != true {
        return Some(None);
    }
    let (kind, data) = reg::encode(&values::parse_data(e["type"].as_str()?, &e["data"])?);
    Some(Some(Val::Reg { kind, data }))
}
fn number(v: Option<Val>) -> Option<u32> {
    match v {
        Some(Val::Reg { kind: 4, data }) => Some(u32::from_le_bytes(data.try_into().ok()?)),
        _ => None,
    }
}
/// The adapter behind the name the user sees.
fn nic(name: &str) -> Option<String> {
    let k = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"SYSTEM\CurrentControlSet\Control\Network\{4d36e972-e325-11ce-bfc1-08002be10318}").ok()?;
    k.enum_keys().flatten().find(|g| k.open_subkey(format!(r"{g}\Connection")).and_then(|c| c.get_value::<String, _>("Name")).is_ok_and(|n| n == name))
}

/// What Electron kept about the PC before its changes.
struct Before<'a> {
    hub: &'a Hub,
    dir: &'a Path,
    store: Value,
    text: String,
    undo: Vec<Undo>,
    lost: Vec<String>,
}
impl Before<'_> {
    fn extra(&self, id: &str) -> &Value {
        &self.store[format!("extra:{id}")]["data"]
    }
    /// Another operation of the Optimizer still needs this part.
    fn shared(&self, part: &str, op: &str) -> bool {
        list(self.extra("sys:owners"), part).any(|o| o != op)
    }
    fn tweak(&mut self, id: &str) {
        let e = (self.hub.engine)();
        let owner = e.cat.shown_as(id);
        if e.holds(owner) {
            return self.undo.push(Undo::Item(owner.into()));
        }
        // without a record, or no longer on: already put back
        if self.store[id].is_null() || !matches!(e.status_of(owner).map(|s| s.state), Some(State::On | State::Partial(..))) {
            return;
        }
        let all: Vec<Entry> = dh_optimizer::import::read(&self.text, e.cat, &e.sys.facts(), &*e.sys).into_iter().filter(|x| x.owners.iter().any(|o| o == owner)).collect();
        if all.is_empty() {
            self.lost.push(id.into());
        }
        self.undo.extend(all.into_iter().map(|x| Undo::Set { on: x.on, prev: x.prev, made: x.made }));
    }
    /// The registry values and services of the package itself.
    fn changes(&mut self, id: &str, steps: &[Step]) {
        let snap = self.store[format!("hub:{id}")].clone();
        let same = |k: &str, n: &str| steps.iter().find_map(|s| match s {
            Step::Set { on: on @ Setting::Reg { key, name }, .. } if model::canon(key) == model::canon(k) && name.eq_ignore_ascii_case(n) => Some(on.clone()),
            _ => None,
        });
        let mut left: Vec<&Setting> = vec![];
        for e in list(&snap, "entries") {
            let (Some(k), Some(n)) = (e["key"].as_str(), e["name"].as_str()) else { continue };
            let Some(on) = same(k, n) else { continue };
            match value(e) {
                Some(prev) => {
                    let made = if let Setting::Reg { key, .. } = &on && e["keyExisted"] == false { Some(key.clone()) } else { None };
                    self.undo.push(Undo::Set { on, prev, made });
                }
                None => self.lost.push(on.to_string()),
            }
        }
        for s in steps {
            match s {
                Step::Set { on: on @ Setting::Piece(p), .. } => {
                    let Some(name) = p.strip_prefix("service:") else { continue };
                    let of = |n: &str| list(&snap, "entries").find(|e| e["key"].as_str().is_some_and(|k| k.eq_ignore_ascii_case(&format!("{SERVICES}{name}"))) && e["name"].as_str().is_some_and(|x| x.eq_ignore_ascii_case(n)));
                    let Some(start) = of("Start") else { continue }; // not on this PC, or left out by a condition
                    match value(start).and_then(number).filter(|s| (2..=4).contains(s)) {
                        Some(s) => {
                            let late = of("DelayedAutostart").and_then(value).and_then(number) == Some(1);
                            self.undo.push(piece(p, format!("{s}|{}", u8::from(late && s == 2))));
                        }
                        None => left.push(on),
                    }
                }
                Step::Tree(k) => {
                    let gone = |c: &Value| c["deleteKey"] == true && c["key"].as_str().is_some_and(|x| model::canon(x) == model::canon(k));
                    if list(&snap, "applied").any(gone) {
                        self.lost.push(k.clone()); // Electron deleted keys without a copy
                    }
                }
                _ => {}
            }
        }
        self.lost.extend(left.iter().map(|s| s.to_string()));
    }
    fn task(&mut self, t: &Value, steps: &[Step]) {
        let full = format!("task:{}{}", t["path"].as_str().unwrap_or_default(), t["name"].as_str().unwrap_or_default());
        let Some(on) = steps.iter().find_map(|s| match s {
            Step::Set { on: Setting::Piece(p), .. } if p.eq_ignore_ascii_case(&full) => Some(p),
            _ => None,
        }) else { return };
        let was = t["previous"].as_str().filter(|p| t["existed"] == true && t["state"] != *p);
        if let Some(w @ ("enabled" | "disabled")) = was {
            self.undo.push(piece(on, if w == "enabled" { "on" } else { "off" }));
        }
    }
    /// An operation of the Optimizer that keeps its own notes in Electron. No notes: it was already undone there.
    fn op(&mut self, id: &str) {
        let op = model::item_of(id);
        if (self.hub.engine)().holds(&op) {
            return self.undo.push(Undo::Item(op));
        }
        let word = |v: &Value| v.as_str().filter(|w| matches!(*w, "Enabled" | "Disabled")).map(String::from);
        let mut bad = false;
        match id {
            "op:disableVisualEffects" => self.tweak("group:visualEffects"),
            "op:kernelExtreme" => {
                for t in ["group:kernelCore", "tweak:mmcssGames"] {
                    if !self.shared(t, &op) {
                        self.tweak(t);
                    }
                }
            }
            "op:disableServices" => {
                for s in list(&self.extra("services:redundant").clone(), "services") {
                    let name = ["WSearch", "DiagTrack", "CDPSvc", "lfsvc"].into_iter().find(|n| s["name"].as_str().is_some_and(|x| x.eq_ignore_ascii_case(n)));
                    let start = match s["startArg"].as_str() {
                        Some("auto") => "2|0",
                        Some("delayed-auto") => "2|1",
                        Some("demand") => "3|0",
                        Some("disabled") => "4|0",
                        _ => "",
                    };
                    match name.filter(|_| !start.is_empty()) {
                        Some(n) => self.undo.push(piece(format!("service:{n}"), format!("{start}|{}", if s["wasRunning"] == true { "run" } else { "stop" }))),
                        None => bad = true,
                    }
                }
            }
            "op:networkExtreme" => {
                let x = self.extra("sys:networkExtreme").clone();
                for (k, n) in [("rsc", "ReceiveSegmentCoalescing"), ("rss", "ReceiveSideScaling")] {
                    match word(&x[k]) {
                        Some(w) => self.undo.push(piece(format!("offload:{n}"), w)),
                        None => bad |= !x[k].is_null(),
                    }
                }
            }
            "op:advancedNetwork" => {
                for e in list(&self.store["network:advanced"].clone(), "entries") {
                    let (Some(k), Some(n)) = (e["key"].as_str(), e["name"].as_str()) else { continue };
                    let on = Setting::Reg { key: k.into(), name: n.into() };
                    if !(self.hub.engine)().cat.may_touch(&on) && !(model::canon(k) == model::canon(PSCHED) && n == "NonBestEffortLimit") {
                        continue;
                    }
                    match value(e) {
                        Some(prev) => self.undo.push(Undo::Set { on, prev, made: None }),
                        None => bad = true,
                    }
                }
                for a in list(&self.extra("network:eee").clone(), "adapters") {
                    // an adapter that is gone has nothing to put back
                    if let (Some(g), Some(v)) = (a["name"].as_str().and_then(nic), a["value"].as_str().filter(|v| v.parse::<u8>().is_ok())) {
                        self.undo.push(piece(format!("eee:{g}"), v));
                    }
                }
            }
            "op:msiMode" => {
                for e in list(&self.store["msi:display"].clone(), "entries") {
                    let (Some(k), Some(n)) = (e["key"].as_str(), e["name"].as_str()) else { continue };
                    let on = Setting::Reg { key: k.into(), name: n.into() };
                    if n == "MSISupported" && (self.hub.engine)().cat.may_touch(&on) {
                        match value(e) {
                            Some(prev) => self.undo.push(Undo::Set { on, prev, made: None }),
                            None => bad = true,
                        }
                    }
                }
            }
            "op:cpuUnpark" => {
                let x = self.extra("sys:cpuUnpark").clone();
                for p in std::iter::once(&x).chain(list(&x, "others")).filter(|p| p.is_object()) {
                    for n in ["CPMINCORES", "CPMAXCORES"] {
                        let on = format!("cpu:{}:{n}", p["scheme"].as_str().unwrap_or_default());
                        let ok = (self.hub.engine)().cat.may_touch(&Setting::Piece(on.clone()));
                        match p[n].as_str().filter(|v| ok && v.parse::<u32>().is_ok_and(|v| v <= 100)) {
                            Some(v) => self.undo.push(piece(on, v)),
                            None => bad = true,
                        }
                    }
                }
            }
            "op:powerPlanHighPerformance" | "op:powerPlanUltimate" => {
                // a plan that no longer exists, or was never written down: Balanced, as Electron does
                let old = read(&self.dir.join("optimizer_power_previous.json"))["guid"].as_str().unwrap_or_default().to_lowercase();
                let there = dh_optimizer::win::plans().iter().any(|g| format!("{g:?}").eq_ignore_ascii_case(&old));
                self.undo.push(piece("power", if there { &old } else { "balanced" }));
            }
            "op:removeCapabilities" => {
                let x = self.extra("sys:capabilities").clone();
                for n in list(&x, "removed").filter_map(Value::as_str) {
                    let on = format!("capability:{}", n.split('~').next().unwrap_or_default());
                    if (self.hub.engine)().cat.may_touch(&Setting::Piece(on.clone())) { self.undo.push(piece(on, "Installed")) } else { bad = true }
                }
                if x["recall"] == true {
                    self.undo.push(piece("feature:Recall", "Enabled"));
                }
            }
            _ => {}
        }
        if matches!(id, "op:kernelExtreme" | "op:timerTuning") {
            let x = &self.extra("sys:bcd")["disabledynamictick"];
            let was = match x.as_str().map(str::to_lowercase).as_deref() {
                Some("-") => Some(""),
                Some("yes" | "sim" | "true" | "on") => Some("Yes"),
                Some("no" | "não" | "nao" | "false" | "off") => Some("No"),
                _ => None,
            };
            if !x.is_null() && !self.shared("sys:bcd", &op) {
                match was {
                    Some(w) => self.undo.push(piece("bcd:disabledynamictick", w)),
                    None => bad = true,
                }
            }
        }
        if id == "op:kernelExtreme" && !self.shared("sys:lastaccess", &op) {
            // fsutil shows the low part of the value in the registry
            if let Some(v) = self.extra("sys:lastaccess")["value"].as_u64().filter(|v| *v <= 3) {
                self.undo.push(piece("lastaccess", (0x8000_0000 + v).to_string()));
            }
        }
        if bad {
            self.lost.push(op);
        }
    }
}

/// How to undo what this record did.
fn undo(hub: &Hub, dir: &Path, r: &Value) -> (Vec<Undo>, Vec<String>) {
    let pkg = &r["pkg"];
    let steps: Vec<Step> = list(pkg, "items").map(model::step).collect();
    let named: Vec<String> = list(pkg, "items").filter_map(|i| i["use"].as_str().or(i["op"].as_str())).map(|f| f.strip_prefix("darkhub:").unwrap_or(f).to_string()).collect();
    let text = std::fs::read_to_string(dir.join("optimizer_undo_store.json")).unwrap_or_default();
    let mut b = Before { hub, dir, store: serde_json::from_str(&text).unwrap_or_default(), text, undo: vec![], lost: vec![] };
    // in the order Electron made them: they go back from the last to the first
    for t in list(r, "tweaksAdded").filter_map(Value::as_str) {
        let by_op = || named.iter().filter_map(|n| BUILTINS.get(n)?.tweak_ids.as_ref()).any(|l| l.iter().any(|x| x == t));
        if named.iter().any(|n| n == t) || by_op() {
            b.tweak(t);
        }
    }
    if r["changeSet"].is_object() {
        b.changes(pkg["id"].as_str().unwrap_or_default(), &steps);
    }
    list(r, "tasks").for_each(|t| b.task(t, &steps));
    for o in list(r, "opsApplied").filter_map(Value::as_str) {
        if named.iter().any(|n| n == o) && BUILTINS.get(o).is_some_and(|b| b.reversible) {
            b.op(o);
        }
    }
    (b.undo, b.lost)
}

impl Hub {
    /// Brings what is new in the Electron edition's list. Returns the packages that only the Hub's signature can admit.
    pub(super) fn import(&self, electron: &Path) -> Vec<Value> {
        if self.unread {
            return vec![];
        }
        let old = read(&electron.join("hub/installed.json"));
        let mut wait = vec![];
        for (id, r) in old["packages"].as_object().into_iter().flatten() {
            let mark = mark(id, r);
            {
                let mut d = lock(&self.data);
                if r["pkg"]["id"] != id.as_str() || d.seen.contains(&mark) || d.packages.contains_key(id) {
                    continue;
                }
                // versions before this one brought the extensions, once: one that is missing was removed here
                if d.imported && r["pkg"]["type"] == "extension" {
                    d.seen.insert(mark);
                    continue;
                }
            }
            if model::check(&r["pkg"], false).is_ok() {
                self.bring(electron, r, false);
            } else if model::check(&r["pkg"], true).is_ok() && r["pkg"]["type"] != "extension" {
                wait.push(r.clone());
            }
        }
        *lock(&self.waiting) = wait.iter().map(|r| model::text(&r["pkg"]["name"], crate::lang())).collect();
        wait
    }
    /// Official packages may do more, so the file is not believed: the Hub must have signed this very package.
    pub(super) fn import_official(&self, electron: &Path, wait: Vec<Value>) {
        let left: Vec<Value> = wait.into_iter().filter(|r| {
            let s = |k: &str| r["pkg"][k].as_str().unwrap_or_default();
            let ok = self.download(s("id"), s("version")).is_ok_and(|d| d.official && d.pkg == r["pkg"]);
            if ok {
                self.bring(electron, r, true);
            }
            !ok
        }).collect();
        *lock(&self.waiting) = left.iter().map(|r| model::text(&r["pkg"]["name"], crate::lang())).collect();
    }
    fn bring(&self, electron: &Path, r: &Value, official: bool) {
        let id = r["pkg"]["id"].as_str().unwrap_or_default();
        let Ok(risk) = model::check(&r["pkg"], official) else { return };
        let (undo, lost) = if r["pkg"]["type"] == "extension" {
            let file = format!("ext-data/{id}.json");
            if let Ok(b) = std::fs::read(electron.join("hub").join(&file)) {
                _ = settings::write_atomic(&self.dir.join(&file), &b); // its settings; it starts again without them
            }
            Default::default()
        } else {
            undo(self, electron, r)
        };
        let why: Vec<&str> = r["installError"].as_str().into_iter().chain(list(r, "undoErrors").filter_map(Value::as_str)).collect();
        let source = if official || r["source"]["tier"] != "official" { r["source"].clone() } else { json!({}) };
        let rec = Record { pkg: r["pkg"].clone(), risk, at: r["installedAt"].as_str().unwrap_or_default().into(), source, undo, problem: (r["status"] == "partial").then(|| why.join("; ")), lost };
        let mut d = lock(&self.data);
        if d.packages.contains_key(id) {
            return; // installed here while the Hub was asked: its own way back stays
        }
        d.packages.insert(id.into(), rec);
        d.seen.insert(mark(id, r));
        drop(d);
        _ = self.write(); // not saved: read again next time
    }
}
fn mark(id: &str, r: &Value) -> String {
    format!("{id}@{}", r["installedAt"].as_str().unwrap_or_default())
}
/// What removing the package leaves as it is.
pub(super) fn lost_note(lost: &[String]) -> Option<Say> {
    let l = lost.join("; ");
    (!lost.is_empty()).then(|| say!("Isto não volta sozinho, porque falta um registro confiável do valor anterior: {}", "This does not go back by itself, because there is no record of the previous value to trust: {}", l))
}

#[cfg(test)]
mod tests {
    use super::super::test_hub;
    use super::*;
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};

    fn write(dir: &Path, packages: Value, store: Value) {
        std::fs::create_dir_all(dir.join("hub")).unwrap();
        std::fs::write(dir.join("hub/installed.json"), json!({ "packages": packages }).to_string()).unwrap();
        std::fs::write(dir.join("optimizer_undo_store.json"), store.to_string()).unwrap();
    }

    #[test]
    fn a_package_of_electron_is_undone_here() {
        let (h, key) = test_hub("import");
        let root = RegKey::predef(HKEY_CURRENT_USER).create_subkey(&key[5..]).unwrap().0;
        // as Electron left it
        root.set_value("a", &5u32).unwrap();
        root.create_subkey("new").unwrap().0.set_value("n", &"x").unwrap();
        root.set_value("other", &1u32).unwrap();
        let mut pkg = model::test_pkg(json!([
            { "registry": { "path": key, "name": "a", "type": "dword", "value": 5 } },
            { "registry": { "path": format!("{key}\\new"), "name": "n", "type": "string", "value": "x" } },
            { "registry": { "path": format!("{key}\\gone"), "deleteKey": true } },
            { "registry": { "path": key, "name": "odd", "type": "dword", "value": 5 } },
        ]));
        pkg["id"] = "eu.velho".into();
        let mut evil = pkg.clone();
        evil["id"] = "eu.mau".into();
        evil["items"] = json!([{ "registry": { "path": r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "name": "x", "type": "string", "value": "x" } }]);
        let rec = |p: &Value| json!({ "pkg": p, "risk": "low", "steps": [], "installedAt": "2026-01-02T03:04:05.000Z", "tweaksAdded": ["tweak:notDeclared"], "tasks": [{ "path": "\\", "name": "x", "existed": true, "state": "disabled", "previous": "enabled" }], "opsApplied": ["op:timerTuning"], "changeSet": { "id": "hub:eu.velho", "changes": [] }, "source": { "tier": "official" } });
        let e = h.dir.join("electron");
        write(&e, json!({ "eu.velho": rec(&pkg), "eu.mau": rec(&evil), "eu.outro": rec(&pkg) }), json!({ "hub:eu.velho": {
            "applied": [{ "key": format!("{key}\\gone"), "deleteKey": true }],
            "entries": [
                { "key": key.to_uppercase(), "name": "A", "existed": true, "keyExisted": true, "type": "REG_SZ", "data": "before" },
                { "key": format!("{key}\\new"), "name": "n", "existed": false, "keyExisted": false },
                { "key": key, "name": "odd", "unknown": true },
                { "key": key, "name": "other", "existed": true, "type": "REG_DWORD", "data": "9" }
            ] } }));
        let before = std::fs::read(e.join("hub/installed.json")).unwrap();
        let wait = h.import(&e);
        assert_eq!(wait.iter().map(|w| w["pkg"]["id"].as_str().unwrap()).collect::<Vec<_>>(), ["eu.mau"], "waits for the Hub's signature, not trusted");
        let l = h.list();
        assert_eq!(l.len(), 1, "neither the forbidden one nor the one with another name");
        assert_eq!((l[0].undo.len(), l[0].lost.len()), (2, 2), "{:?} {:?}", l[0].undo, l[0].lost);
        assert!(l[0].source["tier"].is_null(), "the file cannot call itself official");
        let said = h.uninstall("eu.velho").unwrap();
        assert!(said.en.contains("gone") && said.en.contains("odd"), "{}", said.en);
        assert_eq!(root.get_value::<String, _>("a").unwrap(), "before");
        assert!(root.open_subkey("new").is_err());
        assert_eq!(root.get_value::<u32, _>("other").unwrap(), 1, "not declared by the package: not touched");
        h.import(&e);
        assert!(h.list().is_empty(), "removed here: does not come back");
        assert_eq!(std::fs::read(e.join("hub/installed.json")).unwrap(), before);
        _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&key[5..]);
        std::fs::remove_dir_all(&h.dir).unwrap();
    }

    /// Only reads this PC; the journal is in the temporary folder.
    #[test]
    fn operations_services_and_tasks() {
        use dh_optimizer::engine::Engine;
        let (mut h, _) = test_hub("import-ops");
        std::sync::Arc::get_mut(&mut h).unwrap().engine = || {
            static E: std::sync::LazyLock<Engine> = std::sync::LazyLock::new(|| Engine::new(dh_optimizer::catalog::catalog(), Box::new(dh_optimizer::win::Win), std::env::temp_dir().join(format!("dh-hub-ops-{}.json", std::process::id()))));
            &E
        };
        let ops = ["timerTuning", "kernelExtreme", "disableServices", "networkExtreme", "cpuUnpark", "removeCapabilities", "powerPlanUltimate"];
        let mut items: Vec<Value> = ops.iter().map(|o| json!({ "op": format!("darkhub:op:{o}") })).collect();
        items.push(json!({ "service": { "name": "Spooler", "startType": "disabled" } }));
        items.push(json!({ "task": { "path": r"\Microsoft\Windows\Autochk\", "name": "Proxy", "state": "disabled" } }));
        let pkg = model::test_pkg(json!(items));
        assert!(model::check(&pkg, false).is_ok());
        let plan = "381b4222-f694-41f0-9685-ff5bb260df2f";
        let r = json!({ "pkg": pkg, "opsApplied": ops.map(|o| format!("op:{o}")), "changeSet": {}, "tasks": [{ "path": r"\Microsoft\Windows\Autochk\", "name": "Proxy", "existed": true, "state": "disabled", "previous": "enabled" }] });
        let e = h.dir.join("electron");
        write(&e, json!({}), json!({
            "hub:eu.teste": { "entries": [{ "key": format!("{SERVICES}Spooler"), "name": "Start", "existed": true, "type": "REG_DWORD", "data": "2" }, { "key": format!("{SERVICES}Spooler"), "name": "DelayedAutostart", "existed": true, "type": "REG_DWORD", "data": "1" }] },
            "extra:sys:owners": { "data": { "sys:bcd": ["optimizer:timerTuning", "optimizer:kernelExtreme"], "sys:lastaccess": ["optimizer:kernelExtreme"] } },
            "extra:sys:bcd": { "data": { "disabledynamictick": "-" } },
            "extra:sys:lastaccess": { "data": { "value": 2 } },
            "extra:services:redundant": { "data": { "services": [{ "name": "WSearch", "startArg": "delayed-auto", "wasRunning": true }, { "name": "WinDefend", "startArg": "disabled" }] } },
            "extra:sys:networkExtreme": { "data": { "rsc": "Enabled", "rss": "Enabled; calc" } },
            "extra:sys:cpuUnpark": { "data": { "scheme": plan, "CPMINCORES": "10", "CPMAXCORES": "-" } },
            "extra:sys:capabilities": { "data": { "removed": ["Microsoft.Windows.WordPad~~~~0.0.1.0", "Evil~~"], "recall": true } }
        }));
        let (u, lost) = undo(&h, &e, &r);
        let got: Vec<String> = u.iter().map(|u| match u {
            Undo::Set { on, prev: Some(Val::Text(t)), .. } => format!("{on}={t}"),
            u => format!("{u:?}"),
        }).collect();
        assert_eq!(got, [
            "service:Spooler=2|1", r"task:\Microsoft\Windows\Autochk\Proxy=on", "lastaccess=2147483650", "service:WSearch=2|1|run", "offload:ReceiveSegmentCoalescing=Enabled",
            &format!("cpu:{plan}:CPMINCORES=10"), "capability:Microsoft.Windows.WordPad=Installed", "feature:Recall=Enabled", "power=balanced",
        ]);
        assert_eq!(lost, ["optimizer:disableServices", "optimizer:networkExtreme", "optimizer:cpuUnpark", "optimizer:removeCapabilities"]);
        std::fs::remove_dir_all(&h.dir).unwrap();
    }

    /// The whole way of a service: as Electron left it, and back.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_a_service_of_electron_goes_back() {
        dh_core::sys::only_in_vm();
        use dh_optimizer::engine::Sys;
        let win = dh_optimizer::win::Win;
        let on = Setting::Piece("service:Fax".into());
        let on = if win.read(std::slice::from_ref(&on))[0] == Ok(None) { Setting::Piece("service:Spooler".into()) } else { on };
        let was = win.read(std::slice::from_ref(&on)).remove(0).unwrap().unwrap();
        win.write(&on, Some(&Val::Text("4|0".into()))).unwrap();
        let name = on.to_string().replace("service:", "");
        let dir = std::env::temp_dir().join("dh-vm-import");
        let h = Hub::open(dir.join("rust"), dir.join("rust"), Box::new(dh_optimizer::win::Win), dh_optimizer::engine::engine);
        let pkg = model::test_pkg(json!([{ "service": { "name": name, "startType": "disabled" } }]));
        write(&dir, json!({ "eu.teste": { "pkg": pkg, "installedAt": "x", "changeSet": {} } }), json!({ "hub:eu.teste": { "entries": [{ "key": format!("{SERVICES}{name}"), "name": "Start", "existed": true, "type": "REG_DWORD", "data": "3" }] } }));
        h.import(&dir);
        h.uninstall("eu.teste").unwrap();
        let now = win.read(std::slice::from_ref(&on)).remove(0).unwrap().unwrap();
        win.write(&on, Some(&was)).unwrap();
        assert!(matches!(now, Val::Text(t) if t.starts_with("3|0")));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
