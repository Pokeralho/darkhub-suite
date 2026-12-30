//! Reads, once, what the Electron edition recorded before changing the registry, so its changes can be undone here too.
use crate::catalog::{Catalog, Facts, GPU_PREFERENCES, INTERFACES, LAYERS};
use crate::engine::{Entry, Setting, Sys, TEMPORARY, Val};
use serde_json::Value;
use sysops_core::{reg, values};

/// Entries of `optimizer_undo_store.json`. A tweak with any part that is not understood is left out whole.
pub fn read(text: &str, cat: &Catalog, facts: &Facts, sys: &dyn Sys) -> Vec<Entry> {
    let Ok(Value::Object(store)) = serde_json::from_str::<Value>(text) else { return vec![] };
    let mut out: Vec<Entry> = vec![];
    for (id, snap) in &store {
        let Some(item) = cat.get(id) else { continue };
        let wants = cat.wants(item, facts, sys);
        let owner = cat.shown_as(id);
        let got: Option<Vec<Entry>> = snap["entries"].as_array().into_iter().flatten().filter(|e| e["unknown"] != true).filter_map(|e| (|| {
            let on = Setting::Reg { key: e["key"].as_str()?.into(), name: e["name"].as_str()?.into() };
            let prev = if e["existed"] == true {
                let (kind, data) = reg::encode(&values::parse_data(e["type"].as_str()?, &e["data"])?);
                Some(Val::Reg { kind, data })
            } else {
                None
            };
            let want = match wants.iter().find(|w| w.on.to_string().eq_ignore_ascii_case(&on.to_string())) {
                Some(w) => w.to.clone(),
                // the tweak no longer sets this one, or is not offered on this PC any more: what is there now goes back all the same
                None if cat.may_touch(&on) => match sys.read(std::slice::from_ref(&on)).remove(0).ok()?.or(prev.clone()) {
                    Some(now) => now,
                    None => return Some(None), // not there, and it was not there before
                },
                None => return None,
            };
            Some(Some(Entry { on, prev, made: None, want, owners: vec![owner.into()] }))
        })().map_or(Some(None), |x| x.map(Some))).collect();
        for e in got.unwrap_or_default() {
            match out.iter_mut().find(|o| o.on == e.on) {
                Some(o) => o.owners.extend(e.owners),
                None => out.push(e),
            }
        }
    }
    // servers of the network adapter before the first change
    let dns = &store.get("extra:dns:last").map_or(Value::Null, |d| d["data"].clone());
    if let (Some(guid), Some(list)) = (dns["guid"].as_str(), dns["servers"].as_array()) {
        let ips: Vec<&str> = list.iter().filter_map(Value::as_str).filter(|i| crate::dns::usable(i)).collect();
        let fixed = dns["wasStatic"] == true && !ips.is_empty();
        let on = Setting::Piece(format!("dns:{guid}"));
        if let Some(Ok(Some(now))) = cat.may_touch(&on).then(|| sys.read(std::slice::from_ref(&on)).remove(0)) {
            out.push(Entry { on, prev: Some(Val::Text(if fixed { ips.join(",") } else { "auto".into() })), made: None, want: now, owners: vec![crate::dns::OWNER.into()] });
        }
    }
    out
}

/// When it was saved and what it holds: `latency-undo.json`, there only while Ultra Low Latency of the Electron edition is on or
/// was cut short.
pub fn ultra(text: &str) -> (u64, Value) {
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    if v["version"].as_u64() == Some(1) { (v["savedAt"].as_u64().unwrap_or(0), v) } else { (0, Value::Null) }
}

/// The values from before, as if this edition had recorded them. What does not have the expected shape is left out.
pub fn ultra_entries(v: &Value, sys: &dyn Sys, nic: impl Fn(&str) -> Option<String>) -> Vec<Entry> {
    let u = &v["undo"];
    let mut old: Vec<(&str, Setting, Option<Val>)> = vec![];
    let piece = |p: String| Setting::Piece(p);
    let reg = |key: &str, name: &str| Setting::Reg { key: key.into(), name: name.into() };
    let text = |v: &Value| v.as_str().filter(|s| !s.is_empty() && s.len() <= 512).map(crate::latency::sz);
    let exe = |part: &Value| part["exePath"].as_str().or(v["exePath"].as_str()).filter(|e| crate::apps::valid_exe(e)).map(str::to_string);
    if let Some(p) = u["powerPlan"]["prev"].as_str() {
        old.push(("powerPlanHigh", piece("power".into()), Some(Val::Text(p.to_lowercase()))));
    }
    if let Some(prev) = u["mouseAccel"]["prev"].as_object() {
        old.extend(["MouseSpeed", "MouseThreshold1", "MouseThreshold2"].map(|n| ("disableMouseAcceleration", reg(crate::win::MOUSE, n), prev.get(n).and_then(text))));
    }
    for (part, id, key) in [("fullscreen", "disableFullscreenOptimizations", LAYERS), ("gpuPref", "gpuHighPerformance", GPU_PREFERENCES)] {
        if let (Some(prev), Some(exe)) = (u[part].get("prev"), exe(&u[part])) {
            old.push((id, reg(key, &exe), text(prev)));
        }
    }
    if let Some(n) = u["qos"]["policyName"].as_str() {
        old.push(("qosForExe", piece(format!("qos:{n}")), Some(Val::Text(String::new()))));
    }
    if let Some(guid) = u["nagle"]["key"].as_str().and_then(|k| k.strip_prefix(r"HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\")) {
        old.extend(["TcpAckFrequency", "TCPNoDelay", "TcpDelAckTicks"].map(|n| {
            let was = u["nagle"][n].as_u64().and_then(|x| u32::try_from(x).ok());
            ("disableNagle", reg(&format!(r"{INTERFACES}\{guid}"), n), was.map(|x| Val::Reg { kind: 4, data: x.to_le_bytes().into() }))
        }));
    }
    if let (Some(name), Some(prev)) = (u["dns"]["adapter"].as_str(), u["dns"]["prev"].as_array()) && let Some(guid) = nic(name) {
        let ips: Vec<&str> = prev.iter().filter_map(Value::as_str).filter(|i| crate::dns::usable(i)).collect();
        old.push(("dnsCloudflare", piece(format!("dns:{guid}")), Some(Val::Text(if ips.is_empty() { "auto".into() } else { ips.join(",") }))));
    }
    if u["tcpStack"]["optimized"] == true {
        let t = &u["tcpStack"];
        let word = |v: &Value| match v {
            Value::String(s) if matches!(s.as_str(), "enabled" | "disabled" | "allowed") => Some(s.clone()),
            Value::Number(n) => n.as_u64().filter(|n| (2..=8).contains(n)).map(|n| n.to_string()),
            _ => None,
        };
        for (n, was) in [("timestamps", &t["prev"]["timestamps"]), ("ecncapability", &t["prev"]["ecn"]), ("rss", &t["prev"]["rss"]), ("rsc", &t["rscPrev"]), ("maxsynretransmissions", &t["prev"]["maxSyn"]), ("fastopen", &t["prev"]["fastopen"])] {
            if let Some(was) = word(was) {
                old.push(("tcpStack", piece(format!("tcp:{n}")), Some(Val::Text(was))));
            }
        }
    }
    let now = sys.read(&old.iter().map(|o| o.1.clone()).collect::<Vec<_>>());
    old.into_iter().zip(now).filter_map(|((id, on, prev), now)| {
        let want = match (now, &prev) {
            (Ok(Some(now)), _) => now,
            // removed meanwhile, or not readable now: still worth another try at giving back
            (_, Some(prev)) if matches!(on, Setting::Reg { .. }) => prev.clone(),
            _ => return None,
        };
        Some(Entry { on, prev, made: None, want, owners: vec![format!("{TEMPORARY}{id}")] })
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::catalog;
    use crate::win::Win;

    #[test]
    fn brings_the_previous_values() {
        let text = r#"{"tweak:showFileExtensions": {"capturedAt": 1, "entries": [{"key": "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced", "name": "HideFileExt", "existed": true, "type": "REG_DWORD", "data": "1"}]},
            "tweak:longPaths": {"entries": [{"key": "HKLM\\SYSTEM\\CurrentControlSet\\Control\\FileSystem", "name": "LongPathsEnabled", "existed": false}]},
            "tweak:verboseLogon": {"entries": [{"key": "HKLM\\SOFTWARE\\Evil", "name": "x", "existed": true, "type": "REG_SZ", "data": "y"}]},
            "extra:x": {"data": 1}}"#;
        let e = read(text, catalog(), &Default::default(), &Win);
        assert_eq!(e.len(), 2, "{e:?}");
        let find = |n: &str| e.iter().find(|e| e.on.to_string().ends_with(n)).unwrap();
        assert_eq!(find("HideFileExt").prev, Some(Val::Reg { kind: 4, data: vec![1, 0, 0, 0] }));
        assert_eq!(find("LongPathsEnabled").prev, None);
        assert!(read("not json", catalog(), &Default::default(), &Win).is_empty());
    }

    /// A row that a tweak no longer sets does not lose the rest of its record, and goes back as well.
    #[test]
    fn a_dropped_setting_does_not_lose_the_tweak() {
        let k = r"HKCU\Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager";
        let row = |name: &str| format!(r#"{{"key": "{}", "name": "{name}", "existed": true, "type": "REG_DWORD", "data": "1"}}"#, k.replace('\\', r"\\"));
        let text = format!(r#"{{"tweak:blockAdsAndSuggestions": {{"entries": [{}, {}]}}}}"#, row("SoftLandingEnabled"), row("RotatingLockScreenEnabled"));
        let f = crate::engine::tests::Fake::new(26100);
        f.put(k, "RotatingLockScreenEnabled", Val::Reg { kind: 4, data: vec![0, 0, 0, 0] });
        let e = read(&text, catalog(), &f.facts, &f);
        assert_eq!(e.iter().map(|e| (e.prev.clone(), e.want.clone())).collect::<Vec<_>>(), vec![(Some(Val::Reg { kind: 4, data: vec![1, 0, 0, 0] }), Val::Reg { kind: 4, data: vec![0, 0, 0, 0] }); 2]);
    }

    /// Closed by force with everything on: the values from before come back, a forged record reaches nothing else.
    #[test]
    fn ultra_left_on_is_given_back() {
        use crate::engine::tests::{Dir, Fake};
        const G: &str = "{11111111-2222-3333-4444-555555555555}";
        let text = serde_json::json!({"version": 1, "savedAt": 1700000000000u64, "exePath": r"C:\gone.exe", "undo": {
            "powerPlan": {"prev": "381b4222-f694-41f0-9685-ff5bb260df2e"},
            "mouseAccel": {"prev": {"MouseSpeed": "1", "MouseThreshold1": "6"}},
            "qos": {"policyName": "Other"},
            "nagle": {"key": format!(r"HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\{G}"), "TcpAckFrequency": 2, "TCPNoDelay": null},
            "dns": {"adapter": "Ethernet", "prev": []},
            "tcpStack": {"optimized": true, "rscPrev": "enabled", "prev": {"timestamps": "allowed", "ecn": "x & calc", "maxSyn": 4}}
        }}).to_string();
        let f = Fake::new(26100);
        let reg = |n| (format!(r"{INTERFACES}\{G}"), n);
        let num = |v: u32| Val::Reg { kind: 4, data: v.to_le_bytes().into() };
        for n in ["TcpAckFrequency", "TCPNoDelay"] {
            f.put(&reg(n).0, n, num(1));
        }
        for n in ["MouseSpeed", "MouseThreshold1", "MouseThreshold2"] {
            f.put(crate::win::MOUSE, n, crate::latency::sz("0"));
        }
        for (k, v) in [("power", "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c"), ("tcp:rsc", "disabled"), ("tcp:timestamps", "disabled"), ("tcp:maxsynretransmissions", "2"), ("tcp:ecncapability", "disabled"), (&format!("dns:{G}"), "1.1.1.1,1.0.0.1"), ("qos:Other", "x")] {
            f.w.lock().unwrap().pieces.insert(k.into(), v.into());
        }
        let dir = Dir::new("import-ultra");
        let e = dir.engine(&f);
        let (saved, v) = ultra(&text);
        let nic = |n: &str| (n == "Ethernet").then(|| G.to_string());
        assert_eq!(e.import_ultra(saved, || ultra_entries(&v, &f, nic)).unwrap(), 10);
        assert_eq!(e.import_ultra(saved, || unreachable!()).unwrap(), 0);
        for own in e.owners(TEMPORARY) {
            assert_eq!(e.undo(&own).unwrap().failed, []);
        }
        let w = f.w.lock().unwrap();
        for (k, v) in [("power", "381b4222-f694-41f0-9685-ff5bb260df2e"), ("tcp:rsc", "enabled"), ("tcp:timestamps", "allowed"), ("tcp:maxsynretransmissions", "4"), ("tcp:ecncapability", "disabled"), (&format!("dns:{G}"), "auto"), ("qos:Other", "x")] {
            assert_eq!(w.pieces[k], v, "{k}");
        }
        assert_eq!(w.values.values().cloned().collect::<Vec<_>>(), [crate::latency::sz("1"), crate::latency::sz("6"), num(2)]);
        assert_eq!(ultra("nope").0 + ultra(r#"{"version":2,"savedAt":5}"#).0, 0);
    }
}
