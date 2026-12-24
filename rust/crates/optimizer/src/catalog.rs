//! What the Optimizer can change: `catalog.json` (written by `export-catalog.mjs` from the Electron edition) plus the rows that depend on this PC.
use crate::engine::{Setting, Sys, Val};
use dh_core::i18n::I18n;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::LazyLock;
use sysops_core::{reg, values};

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Risk {
    #[default]
    Safe,
    Moderate,
    Advanced,
}

/// Key, value name, type, data to set, data of a standard Windows (`None`: the value does not exist there).
#[derive(Deserialize, Clone, Debug)]
pub struct Row(pub String, pub String, pub String, pub Value, pub Option<Value>);

/// A setting outside the registry: its name (see `win.rs`), the value to set, the value of a standard Windows when there is one.
#[derive(Deserialize, Clone, Debug)]
pub struct Piece(pub String, pub String, pub Option<String>);

#[derive(Deserialize, Clone, Debug)]
pub struct Gpu {
    pub vendor: String,
    pub values: Vec<(String, String, Value)>,
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Item {
    pub id: String,
    pub category: String,
    pub risk: Risk,
    pub admin: bool,
    pub reboot: bool,
    pub security: bool,
    pub recommended: bool,
    pub explorer: bool,
    pub relogin: bool,
    /// Runs once; there is no state to read or undo.
    pub action: bool,
    /// Part of other items, never listed.
    pub group: bool,
    pub live: Vec<String>,
    pub min_build: u32,
    pub max_build: u32,
    pub conflicts: Vec<String>,
    pub uses: Vec<String>,
    pub rows: Vec<Row>,
    pub reset_keys: Vec<String>,
    pub pieces: Vec<Piece>,
    pub dynamic: String,
    pub gpu: Option<Gpu>,
    pub services: Vec<(String, u32)>,
    title: Option<[String; 2]>,
    desc: Option<[String; 2]>,
    warning: Option<[String; 2]>,
}

#[derive(Deserialize)]
pub struct Profile {
    pub id: String,
    pub risk: Risk,
    pub items: Vec<String>,
}

#[derive(Deserialize)]
pub struct Catalog {
    pub items: Vec<Item>,
    #[serde(default)]
    pub profiles: Vec<Profile>,
    #[serde(default)]
    pub bloatware: Vec<(String, String)>,
    #[serde(default)]
    pub dns: Vec<(String, String, String, bool)>,
    #[serde(default)]
    pub features: Vec<(String, String, Vec<String>)>,
    #[serde(default)]
    pub panels: Vec<(String, String, Vec<String>)>,
}

/// One setting an item wants.
#[derive(Clone, Debug)]
pub struct Want {
    pub on: Setting,
    pub to: Val,
    /// Standard Windows: `Some(None)` = the value does not exist; `None` = not known.
    pub usual: Option<Option<Val>>,
}

/// What the machine-dependent items need to know.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub build: u32,
    pub ram_kb: u64,
    /// Registry key of each display adapter driver, with its vendor.
    pub gpus: Vec<(String, String)>,
    /// Interface GUIDs of the physical network adapters in use.
    pub nics: Vec<String>,
    /// GUID of the active power plan.
    pub plan: String,
    /// `Interrupt Management\MessageSignaledInterruptProperties` key of each graphics card present.
    pub msi: Vec<String>,
}

pub const DISPLAY_CLASS: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
/// Compatibility flags and graphics preference of each program (value name: its path).
pub const LAYERS: &str = r"HKCU\Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";
pub const GPU_PREFERENCES: &str = r"HKCU\Software\Microsoft\DirectX\UserGpuPreferences";
pub const PASSWORDLESS: &str = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\PasswordLess\Device";
const SERVICES: &str = r"HKLM\SYSTEM\CurrentControlSet\Services";
pub const INTERFACES: &str = r"HKLM\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces";

static CATALOG: LazyLock<Catalog> = LazyLock::new(|| Catalog::parse(include_str!("catalog.json")).expect("the bundled catalogue is valid"));

pub fn catalog() -> &'static Catalog {
    &CATALOG
}

fn data(kind: &str, v: &Value) -> Val {
    let (kind, bytes) = reg::encode(&values::parse_data(kind, v).expect("types are checked by a test"));
    Val::Reg { kind, data: bytes }
}

fn want(key: String, name: &str, kind: &str, v: &Value, usual: Option<Option<&Value>>) -> Want {
    Want { on: Setting::Reg { key, name: name.into() }, to: data(kind, v), usual: usual.map(|u| u.map(|u| data(kind, u))) }
}

fn piece(name: &str, to: &str, usual: Option<&str>) -> Want {
    Want { on: Setting::Piece(name.into()), to: Val::Text(to.into()), usual: usual.map(|u| Some(Val::Text(u.into()))) }
}

impl Catalog {
    pub fn parse(json: &str) -> serde_json::Result<Self> {
        let mut c: Self = serde_json::from_str(json)?;
        // HAGS is one value with two directions: the second one is the same item with the other number
        if let Some(on) = c.get("group:hags") {
            let mut off = on.clone();
            off.id = "group:hags-off".into();
            off.rows[0].3 = "1".into();
            c.items.push(off);
        }
        Ok(c)
    }

    pub fn get(&self, id: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    /// The operation that shows a tweak in the list, when there is one that does exactly that.
    pub fn shown_as<'a>(&'a self, id: &'a str) -> &'a str {
        self.items.iter().find(|i| i.uses.len() == 1 && i.uses[0] == id).map_or(id, |i| &i.id)
    }

    pub fn listed(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|i| !i.group && self.shown_as(&i.id) == i.id)
    }

    /// Low risk, reversible, no restart: the quick path.
    pub fn recommended(&self) -> Vec<&str> {
        self.items.iter().filter(|i| i.recommended && i.risk == Risk::Safe && !i.security && !i.reboot && !i.group).map(|i| self.shown_as(&i.id)).collect()
    }

    /// Everything the item sets on this PC. Empty: it does not apply here.
    pub fn wants(&self, item: &Item, facts: &Facts, sys: &dyn Sys) -> Vec<Want> {
        if facts.build > 0 && (facts.build < item.min_build || item.max_build > 0 && facts.build > item.max_build) {
            return vec![];
        }
        let mut out: Vec<Want> = item.uses.iter().filter_map(|u| self.get(u)).flat_map(|u| self.wants(u, facts, sys)).collect();
        out.extend(item.rows.iter().map(|r| want(r.0.clone(), &r.1, &r.2, &r.3, Some(r.4.as_ref()))));
        out.extend(item.pieces.iter().map(|p| piece(&p.0, &p.1, p.2.as_deref())));
        if item.dynamic == "existing" {
            // a key that cannot be opened counts as there: only the administrator can tell
            out.retain(|w| matches!(&w.on, Setting::Reg { key, .. } if sys.key_exists(key).unwrap_or(true)));
        }
        if let Some(g) = &item.gpu {
            for (key, _) in facts.gpus.iter().filter(|(_, v)| *v == g.vendor) {
                out.extend(g.values.iter().map(|(n, t, v)| want(key.clone(), n, t, v, Some(None))));
            }
        }
        for (name, start) in &item.services {
            let key = format!(r"{SERVICES}\{name}");
            // never raises a start type, never touches boot drivers (0 and 1), never creates the key of a service that is not there
            let on = Setting::Reg { key: key.clone(), name: "Start".into() };
            if let Ok(Some(Val::Reg { data: b, .. })) = &sys.read(&[on])[0]
                && let Ok(b) = <[u8; 4]>::try_from(&b[..])
                && (2..=*start).contains(&u32::from_le_bytes(b))
            {
                out.push(want(key, "Start", "REG_DWORD", &Value::from(*start), None));
            }
        }
        match item.dynamic.as_str() {
            "svchost" if facts.ram_kb > 0 => out.push(want(r"HKLM\SYSTEM\CurrentControlSet\Control".into(), "SvcHostSplitThresholdInKB", "REG_DWORD", &facts.ram_kb.min(u32::MAX.into()).into(), Some(Some(&3_670_016.into())))),
            "nics" => {
                for g in &facts.nics {
                    for n in ["TcpAckFrequency", "TCPNoDelay"] {
                        out.push(want(format!(r"{INTERFACES}\{g}"), n, "REG_DWORD", &1.into(), Some(None)));
                    }
                    out.push(piece(&format!("eee:{g}"), "0", None));
                }
            }
            "cpu" if !facts.plan.is_empty() => out.extend(["CPMINCORES", "CPMAXCORES"].map(|s| piece(&format!("cpu:{}:{s}", facts.plan), "100", None))),
            "msi" => out.extend(facts.msi.iter().map(|k| want(k.clone(), "MSISupported", "REG_DWORD", &1.into(), Some(None)))),
            _ => {}
        }
        // two parts of one item may ask for the same thing
        let mut seen = HashSet::new();
        out.retain(|w| seen.insert(w.on.clone()));
        out
    }

    /// Could this catalogue have written the setting? The journal is a file any program of the user can edit, and undoing may run as administrator.
    pub fn may_touch(&self, on: &Setting) -> bool {
        let guid = |s: &str| s.len() == 38 && s.starts_with('{') && s.ends_with('}') && s[1..37].chars().all(|c| c.is_ascii_hexdigit() || c == '-');
        match on {
            Setting::Piece(p) => {
                self.items.iter().any(|i| i.pieces.iter().any(|x| x.0 == *p))
                    || p.strip_prefix("eee:").is_some_and(guid)
                    || p.strip_prefix("dns:").is_some_and(guid)
                    || p.strip_prefix("qos:DarkHub-ULLM-").is_some_and(|h| h.len() == 10 && h.bytes().all(|b| b.is_ascii_hexdigit()))
                    || p.strip_prefix("tcp:").is_some_and(|n| crate::win::TCP.iter().any(|t| t.0 == n))
                    || p.strip_prefix("cpu:").and_then(|r| r.split_once(':')).is_some_and(|(g, s)| guid(&format!("{{{g}}}")) && matches!(s, "CPMINCORES" | "CPMAXCORES"))
            }
            Setting::Reg { key, name } => {
                let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
                let (parent, leaf) = key.rsplit_once('\\').unwrap_or(("", key));
                self.items.iter().any(|i| {
                    i.rows.iter().any(|r| same(&r.0, key) && same(&r.1, name))
                        || i.gpu.as_ref().is_some_and(|g| same(parent, DISPLAY_CLASS) && leaf.len() == 4 && leaf.bytes().all(|b| b.is_ascii_digit()) && g.values.iter().any(|v| same(&v.0, name)))
                        || same(name, "Start") && same(parent, SERVICES) && i.services.iter().any(|s| same(&s.0, leaf))
                }) || same(parent, INTERFACES) && guid(leaf) && matches!(name.as_str(), "TcpAckFrequency" | "TCPNoDelay" | "TcpDelAckTicks")
                    || (same(key, LAYERS) || same(key, GPU_PREFERENCES)) && name.to_lowercase().ends_with(".exe")
                    || same(key, PASSWORDLESS) && name == "DevicePasswordLessBuildVersion"
                    || same(key, r"HKLM\SYSTEM\CurrentControlSet\Control") && name == "SvcHostSplitThresholdInKB"
                    || name == "MSISupported" && key.starts_with(r"HKLM\SYSTEM\CurrentControlSet\Enum\PCI\") && key.ends_with(r"\Device Parameters\Interrupt Management\MessageSignaledInterruptProperties")
            }
        }
    }
}

impl Item {
    fn text(&self, t: &I18n, field: &str, own: &Option<[String; 2]>) -> String {
        if let Some(own) = own {
            return t.tx(&own[0], &own[1]).into();
        }
        let key = format!("optimizer.audit.{}.{}.{field}", if self.id.starts_with("tweak:") { "tweak" } else { "op" }, self.id);
        let s = t.t(&key);
        if s == key { String::new() } else { s.into() }
    }
    pub fn title(&self, t: &I18n) -> String {
        self.text(t, if self.id.starts_with("tweak:") { "title" } else { "name" }, &self.title)
    }
    pub fn desc(&self, t: &I18n) -> String {
        self.text(t, "desc", &self.desc)
    }
    /// Empty when there is nothing special to know.
    pub fn warning(&self, t: &I18n) -> String {
        self.text(t, "warning", &self.warning)
    }
    /// Applying it asks first.
    pub fn asks(&self, t: &I18n) -> bool {
        self.risk == Risk::Advanced || self.security || !self.warning(t).is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;

    fn root() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    /// The list of the Electron edition, from its generated map and from its sources: no item may get lost.
    #[test]
    fn has_every_item_of_the_electron_edition() {
        let ids = |s: &str| -> HashSet<String> { regex::Regex::new(r"(?:tweak|group|optimizer):[A-Za-z][A-Za-z0-9]*").unwrap().find_iter(s).map(|m| m.as_str().to_string()).filter(|x| x != "optimizer:revert").collect() };
        let map = ids(&std::fs::read_to_string(root().join("docs/map/CATALOG.md")).unwrap());
        let ours: HashSet<String> = catalog().items.iter().map(|i| i.id.clone()).filter(|i| i != "group:hags-off").collect();
        assert_eq!(map.difference(&ours).collect::<Vec<_>>(), Vec::<&String>::new());
        assert_eq!(ours.len(), 133);
        let id = regex::Regex::new(r"\bid: '((?:tweak|group|optimizer):[A-Za-z0-9]+)'").unwrap();
        for f in ["DeepTweaksEngine.js", "MoreTweaks.js", "SystemOptimizerService.js"] {
            let js = std::fs::read_to_string(root().join("electron/services/optimizer").join(f)).unwrap();
            let missing: Vec<_> = id.captures_iter(&js).map(|c| c[1].to_string()).filter(|i| !ours.contains(i)).collect();
            assert!(missing.is_empty(), "{f}: {missing:?} (run export-catalog.mjs)");
        }
    }

    #[test]
    fn is_consistent() {
        let c = catalog();
        for i in &c.items {
            for r in &i.rows {
                assert!(values::split_key(&r.0).is_some_and(|k| values::depth(&k.sub) >= 2) && values::valid_name(&r.1), "{}", i.id);
                assert!(values::parse_data(&r.2, &r.3).is_some());
            }
            assert!(i.uses.iter().chain(&i.conflicts).all(|u| c.get(u).is_some()), "{}", i.id);
            assert!(i.action || i.group || !i.rows.is_empty() || !i.pieces.is_empty() || !i.uses.is_empty() || i.gpu.is_some() || !i.services.is_empty() || !i.dynamic.is_empty(), "{} does nothing", i.id);
            for lang in [Lang::Pt, Lang::En] {
                let t = I18n::new(lang);
                assert!(i.group || !i.title(&t).is_empty() && !i.desc(&t).is_empty(), "{} has no text", i.id);
            }
        }
        assert!(c.profiles.iter().flat_map(|p| &p.items).all(|i| c.get(i).is_some()));
        assert_eq!((c.profiles.len(), c.bloatware.len(), c.features.len(), c.panels.len()), (5, 30, 8, 19));
        assert!(c.recommended().len() > 3 && c.recommended().iter().all(|i| !c.get(i).unwrap().asks(&I18n::new(Lang::En))));
    }

    #[test]
    fn a_forged_journal_cannot_reach_other_settings() {
        let reg = |k: &str, n: &str| Setting::Reg { key: k.into(), name: n.into() };
        let c = catalog();
        assert!(!c.may_touch(&reg(r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run", "x")));
        assert!(!c.may_touch(&reg(r"HKLM\SYSTEM\CurrentControlSet\Services\WinDefend", "Start")));
        assert!(!c.may_touch(&reg(r"HKLM\SYSTEM\CurrentControlSet\Services\Fax", "ImagePath")));
        assert!(c.may_touch(&reg(r"HKLM\SYSTEM\CurrentControlSet\Services\Fax", "Start")));
        assert!(!c.may_touch(&reg(&format!(r"{INTERFACES}\..\x"), "TCPNoDelay")));
        assert!(!c.may_touch(&Setting::Piece("service:EventLog".into())) && c.may_touch(&Setting::Piece("service:WSearch".into())));
        assert!(!c.may_touch(&Setting::Piece("cpu:x:CPMINCORES".into())));
    }
}
